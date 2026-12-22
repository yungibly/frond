use crate::{net, paths};
use std::fmt::Write as _;
use std::io::Read;
use std::sync::atomic::AtomicU64;

const FEED: &str = "https://www.gutenberg.org/cache/epub/feeds/pg_catalog.csv.gz";

/// One card in the drawer.
pub struct Card {
    pub id: u32,
    pub title: String,
    pub subtitle: String,
    pub authors: String,
    pub subjects: String,
    lt: String,
    la: String,
    lm: String,
    canon: bool,
}

pub struct Catalog {
    pub cards: Vec<Card>,
}

fn fold_into(s: &str, out: &mut String) {
    for c in s.chars().flat_map(|c| c.to_lowercase()) {
        match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => out.push('a'),
            'ç' | 'č' | 'ć' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ě' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' | 'ī' => out.push('i'),
            'ñ' | 'ń' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' | 'ū' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'š' | 'ś' => out.push('s'),
            'ž' | 'ż' => out.push('z'),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            'ß' => out.push_str("ss"),
            '\'' | '’' => {}
            c if c.is_alphanumeric() => out.push(c),
            _ => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
        }
    }
}

/// Lowercased, unaccented, punctuation flattened, with a leading space so
/// that " word" finds the start of a word.
fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 1);
    out.push(' ');
    fold_into(s, &mut out);
    out
}

fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut ws = false;
    for c in s.chars() {
        if c.is_whitespace() {
            ws = true;
        } else {
            if ws && !out.is_empty() {
                out.push(' ');
            }
            ws = false;
            out.push(c);
        }
    }
    out
}

impl Catalog {
    pub fn exists() -> bool {
        paths::catalog().exists()
    }

    /// Sends for the catalog and files a slimmed copy of it. Done once.
    pub fn fetch() -> Result<(), String> {
        let gz = net::get(FEED, 300 << 20)?;
        let mut csv_bytes = Vec::new();
        flate2::read::GzDecoder::new(&gz[..])
            .read_to_end(&mut csv_bytes)
            .map_err(|e| e.to_string())?;
        let mut rdr = csv::ReaderBuilder::new()
            .has_headers(true)
            .flexible(true)
            .from_reader(&csv_bytes[..]);
        let mut out = String::new();
        let mut n = 0usize;
        for rec in rdr.records() {
            let Ok(rec) = rec else { continue };
            if rec.get(1) != Some("Text") {
                continue;
            }
            let lang = rec.get(4).unwrap_or("");
            if !lang.split(';').any(|l| l.trim() == "en") {
                continue;
            }
            let Some(id) = rec.get(0).and_then(|s| s.trim().parse::<u32>().ok()) else {
                continue;
            };
            let raw_title = rec.get(3).unwrap_or("");
            let mut parts = raw_title.lines().map(clean).filter(|s| !s.is_empty());
            let title = parts.next().unwrap_or_default();
            if title.is_empty() {
                continue;
            }
            let subtitle = parts.collect::<Vec<_>>().join(" ");
            let _ = writeln!(
                out,
                "{id}\t{title}\t{subtitle}\t{}\t{}\t{}",
                clean(rec.get(5).unwrap_or("")),
                clean(rec.get(6).unwrap_or("")),
                clean(rec.get(8).unwrap_or("")),
            );
            n += 1;
        }
        if n < 1000 {
            return Err("the catalog arrived, but it did not look like a catalog".into());
        }
        paths::write_atomic(&paths::catalog(), out.as_bytes()).map_err(|e| e.to_string())
    }

    pub fn load() -> Result<Catalog, String> {
        let text = std::fs::read_to_string(paths::catalog()).map_err(|e| e.to_string())?;
        let mut cards = Vec::with_capacity(70_000);
        for line in text.lines() {
            let mut f = line.split('\t');
            let Some(id) = f.next().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let title = f.next().unwrap_or("").to_string();
            let subtitle = f.next().unwrap_or("").to_string();
            let authors = f.next().unwrap_or("").to_string();
            let subjects = f.next().unwrap_or("").to_string();
            let shelves = f.next().unwrap_or("");
            let canon = shelves.contains("Best Books Ever") || shelves.contains("Harvard Classics");
            let lt = fold(&format!("{title} {subtitle}"));
            let la = fold(&authors);
            let lm = fold(&format!("{subjects} {shelves}"));
            cards.push(Card { id, title, subtitle, authors, subjects, lt, la, lm, canon });
        }
        if cards.is_empty() {
            return Err("the catalog is empty".into());
        }
        Ok(Catalog { cards })
    }

    /// Every word you type has to be somewhere on the card. Titles and
    /// authors count for more than subjects.
    pub fn search(&self, query: &str, limit: usize) -> Vec<usize> {
        let folded = fold(query);
        let tokens: Vec<&str> = folded.split_whitespace().collect();
        if tokens.is_empty() {
            return Vec::new();
        }
        let whole = folded.trim();
        let mut hits: Vec<(i32, usize)> = Vec::new();
        'cards: for (i, c) in self.cards.iter().enumerate() {
            let mut score = 0i32;
            for t in &tokens {
                let mut best = 0;
                if let Some(p) = c.lt.find(t) {
                    best = if c.lt.as_bytes()[p - 1] == b' ' { 7 } else { 4 };
                } else if let Some(p) = c.la.find(t) {
                    best = if c.la.as_bytes()[p - 1] == b' ' { 6 } else { 3 };
                } else if c.lm.contains(t) {
                    best = 1;
                }
                if best == 0 {
                    continue 'cards;
                }
                score += best;
            }
            if c.canon {
                score += 3;
            }
            if fold(&c.title).trim() == whole {
                score += 12;
            }
            hits.push((score, i));
        }
        hits.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| self.cards[a.1].title.len().cmp(&self.cards[b.1].title.len()))
                .then_with(|| self.cards[a.1].id.cmp(&self.cards[b.1].id))
        });
        hits.truncate(limit);
        hits.into_iter().map(|h| h.1).collect()
    }
}

/// "Austen, Jane, 1775-1817" as people say it: "Jane Austen".
pub fn pretty_author(raw: &str) -> String {
    let mut people = raw.split(';').map(str::trim).filter(|s| !s.is_empty());
    let all: Vec<&str> = people.clone().collect();
    let first = people
        .find(|p| !p.contains('['))
        .or_else(|| all.first().copied())
        .unwrap_or("");
    let mut s = String::new();
    let mut depth = 0;
    for ch in first.chars() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1i32).max(0),
            _ if depth == 0 => s.push(ch),
            _ => {}
        }
    }
    let parts: Vec<String> = s
        .split(',')
        .map(|p| clean(p))
        .filter(|p| !p.is_empty() && !p.chars().any(|c| c.is_ascii_digit()))
        .collect();
    const HONORS: [&str; 9] = ["Sir", "Lord", "Lady", "Dame", "Saint", "Baron", "Mrs.", "Dr.", "Rev."];
    match parts.len() {
        0 => String::new(),
        1 => parts[0].clone(),
        _ => {
            let second = &parts[1];
            let descriptive = second.contains(" of ")
                || ["Emperor", "King", "Queen", "Pope", "Saint", "Bishop", "Duke", "Earl"]
                    .iter()
                    .any(|t| second.starts_with(t));
            if descriptive {
                parts[0].clone()
            } else if parts.len() >= 3 && HONORS.contains(&parts[2].as_str()) {
                format!("{} {} {}", parts[2], second, parts[0])
            } else {
                format!("{} {}", second, parts[0])
            }
        }
    }
}

/// The whole book in one archive, pictures included. It is unpacked into a
/// folder of its own, and only the kinds of file a book is made of are kept.
/// The archive is slow to come, so a book is opened from its text first and
/// this follows behind.
pub fn fetch_archive(id: u32) -> Result<String, String> {
    let url = format!("https://gutenberg.pglaf.org/cache/epub/{id}/pg{id}-h.zip");
    let bytes = net::get_within(&url, 200 << 20, 1500)?;
    let mut ar = zip::ZipArchive::new(std::io::Cursor::new(&bytes[..])).map_err(|e| e.to_string())?;
    let dir = paths::books().join(id.to_string());
    let tmp = paths::books().join(format!("{id}.unpacking"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let mut html: Option<String> = None;
    let mut total: u64 = 0;
    for i in 0..ar.len().min(20_000) {
        let Ok(mut f) = ar.by_index(i) else { continue };
        if f.is_dir() {
            continue;
        }
        // enclosed_name refuses anything that would land outside the folder.
        let Some(rel) = f.enclosed_name() else { continue };
        let ext = rel.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if !matches!(ext.as_str(), "html" | "htm" | "jpg" | "jpeg" | "png" | "gif") {
            continue;
        }
        let out = tmp.join(&rel);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut file = std::fs::File::create(&out).map_err(|e| e.to_string())?;
        total += std::io::copy(&mut (&mut f).take(200 << 20), &mut file).map_err(|e| e.to_string())?;
        if total > 600 << 20 {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err("the archive is too large".into());
        }
        if matches!(ext.as_str(), "html" | "htm") {
            let name = rel.to_string_lossy().replace('\\', "/");
            if html.is_none() || name.contains("-images") {
                html = Some(name);
            }
        }
    }
    let Some(html) = html else {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err("404: no book in the archive".into());
    };
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&tmp, &dir).map_err(|e| e.to_string())?;
    Ok(format!("{id}/{html}"))
}

/// The book itself, from Project Gutenberg's own mirror, which is where
/// they ask programs to go. It can be slow, so `so_far` tells how much of
/// the book has come.
pub fn fetch_book(id: u32, so_far: &AtomicU64) -> Result<String, String> {
    let base = format!("https://gutenberg.pglaf.org/cache/epub/{id}/pg{id}");
    let limit = 80 << 20;
    let (bytes, name) = match net::get_telling(&format!("{base}-images.html"), limit, so_far) {
        Ok(b) => (b, format!("{id}.html")),
        // Only a book that has no such page is worth asking for again.
        Err(why) if !why.contains("404") => return Err(why),
        Err(first) => match net::get_telling(&format!("{base}.txt"), limit, so_far) {
            Ok(b) => (b, format!("{id}.txt")),
            Err(_) => return Err(first),
        },
    };
    paths::write_atomic(&paths::books().join(&name), &bytes).map_err(|e| e.to_string())?;
    Ok(name)
}
