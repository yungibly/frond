use crate::{net, paths};
use std::fmt::Write as _;
use std::io::Read;
use std::sync::atomic::AtomicU64;
use std::path::PathBuf;
use std::time::Duration;

const FEED: &str = "https://www.gutenberg.org/cache/epub/feeds/pg_catalog.csv.gz";

/// Books are added every day, but not so many that a month matters.
const KEEPS: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// When a newer catalog could not be had, how long before asking again.
const LATER: Duration = Duration::from_secs(20 * 60 * 60);

/// The languages other than English that read properly in frond, by the
/// letters the library files them under. A book in none of these is left
/// out. That is so of a few in Hebrew, Arabic and Persian, which run from
/// right to left, as some terminals print them and others do not, and of a
/// few in Telugu, whose letters join into shapes most terminals pull apart.
const TONGUES: [(&str, &str); 54] = [
    ("af", "Afrikaans"),
    ("ang", "Old English"),
    ("arp", "Arapaho"),
    ("bg", "Bulgarian"),
    ("bgs", "Bagobo"),
    ("br", "Breton"),
    ("ca", "Catalan"),
    ("ceb", "Cebuano"),
    ("cs", "Czech"),
    ("csb", "Kashubian"),
    ("cy", "Welsh"),
    ("da", "Danish"),
    ("de", "German"),
    ("el", "Greek"),
    ("enm", "Middle English"),
    ("eo", "Esperanto"),
    ("es", "Spanish"),
    ("et", "Estonian"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("fur", "Friulian"),
    ("fy", "Frisian"),
    ("ga", "Irish"),
    ("gl", "Galician"),
    ("gla", "Gaelic"),
    ("grc", "Ancient Greek"),
    ("hu", "Hungarian"),
    ("ia", "Interlingua"),
    ("ilo", "Ilocano"),
    ("is", "Icelandic"),
    ("it", "Italian"),
    ("iu", "Inuktitut"),
    ("ja", "Japanese"),
    ("la", "Latin"),
    ("mi", "Maori"),
    ("myn", "Mayan"),
    ("nah", "Nahuatl"),
    ("nap", "Neapolitan"),
    ("nl", "Dutch"),
    ("no", "Norwegian"),
    ("oc", "Occitan"),
    ("oji", "Ojibwe"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("rmq", "Calo"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sa", "Sanskrit"),
    ("sco", "Scots"),
    ("sl", "Slovenian"),
    ("sr", "Serbian"),
    ("sv", "Swedish"),
    ("tl", "Tagalog"),
    ("zh", "Chinese"),
];

/// One card in the drawer.
pub struct Card {
    pub id: u32,
    pub title: String,
    pub subtitle: String,
    pub authors: String,
    pub subjects: String,
    english: bool,
    /// The other languages it is in, by name.
    tongue: String,
    /// All that can be looked for on it, folded: the title, then who it is
    /// by, then what it is about.
    words: String,
    /// Where in `words` the second and the third of those begin.
    by: usize,
    about: usize,
    canon: bool,
}

pub struct Catalog {
    pub cards: Vec<Card>,
    /// From before frond kept books that were not in English.
    old_form: bool,
}

fn fold_into(s: &str, out: &mut String) {
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if c.is_ascii() {
            if c != '\'' && !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            c.to_lowercase().for_each(|c| fold_letter(c, out));
        }
    }
}

/// A small letter from beyond the plain twenty-six, as someone would type
/// it who has not got the key.
fn fold_letter(c: char, out: &mut String) {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => out.push('a'),
        'ç' | 'č' | 'ć' | 'ĉ' | 'ċ' => out.push('c'),
        'ď' | 'đ' | 'ð' | 'ḋ' | 'ḍ' => out.push('d'),
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ě' | 'ę' | 'ẽ' => out.push('e'),
        'ĝ' | 'ğ' | 'ġ' => out.push('g'),
        'ĥ' | 'ḥ' => out.push('h'),
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ĭ' | 'ı' => out.push('i'),
        'ĵ' => out.push('j'),
        'ł' => out.push('l'),
        'ṁ' => out.push('m'),
        'ñ' | 'ń' | 'ň' | 'ṇ' => out.push('n'),
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => out.push('o'),
        'ř' | 'ṛ' => out.push('r'),
        'š' | 'ś' | 'ŝ' | 'ş' | 'ș' | 'ṣ' => out.push('s'),
        'ť' | 'ţ' | 'ț' | 'ṭ' | 'ṫ' => out.push('t'),
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ŭ' | 'ů' | 'ű' => out.push('u'),
        'ý' | 'ÿ' => out.push('y'),
        'ž' | 'ż' | 'ź' | 'ẓ' => out.push('z'),
        'æ' => out.push_str("ae"),
        'œ' => out.push_str("oe"),
        'ß' => out.push_str("ss"),
        'þ' => out.push_str("th"),
        'ά' | 'ὰ' | 'ᾶ' | 'ἀ' | 'ἁ' | 'ἄ' => out.push('α'),
        'έ' | 'ὲ' | 'ἐ' | 'ἑ' | 'ἔ' => out.push('ε'),
        'ή' | 'ὴ' | 'ῆ' | 'ἠ' | 'ἡ' | 'ἦ' => out.push('η'),
        'ί' | 'ὶ' | 'ῖ' | 'ἰ' | 'ἱ' | 'ϊ' | 'ΐ' => out.push('ι'),
        'ό' | 'ὸ' | 'ὀ' | 'ὁ' | 'ὅ' => out.push('ο'),
        'ύ' | 'ὺ' | 'ῦ' | 'ὐ' | 'ὑ' | 'ϋ' | 'ΰ' => out.push('υ'),
        'ώ' | 'ὼ' | 'ῶ' | 'ὠ' | 'ὡ' => out.push('ω'),
        'ς' => out.push('σ'),
        'ё' => out.push('е'),
        // Apostrophes, and the marks of other alphabets that stand like
        // them, and accents written as characters of their own.
        '’' | 'ʻ' | 'ʼ' | 'ʹ' | '\u{300}'..='\u{36f}' => {}
        c if c.is_alphanumeric() => out.push(c),
        _ => {
            if !out.ends_with(' ') {
                out.push(' ');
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

/// Languages as the library files them, "fr; la", by name: "French, Latin".
/// The ones frond has no name for are passed over, and so is English.
fn tongues(codes: &str) -> String {
    let mut out = String::new();
    for code in codes.split(';').map(str::trim).filter(|c| *c != "en") {
        if let Some((_, name)) = TONGUES.iter().find(|t| t.0 == code) {
            if !out.is_empty() {
                out.push_str(", ");
            }
            out.push_str(name);
        }
    }
    out
}

fn has_english(codes: &str) -> bool {
    codes.split(';').any(|c| c.trim() == "en")
}

/// True when a word names a language, or is one of the words that do.
fn names(tongue: &str, word: &str) -> bool {
    tongue.split([' ', ',']).any(|w| w.eq_ignore_ascii_case(word))
}

/// The library's own list, cut down to what frond looks things up by: a
/// line to a book. Also says how many there are.
fn slim(csv_bytes: &[u8]) -> (String, usize) {
    let mut rdr = csv::ReaderBuilder::new().has_headers(true).flexible(true).from_reader(csv_bytes);
    let mut out = String::new();
    let mut n = 0usize;
    for rec in rdr.records() {
        let Ok(rec) = rec else { continue };
        if rec.get(1) != Some("Text") {
            continue;
        }
        let codes = clean(rec.get(4).unwrap_or(""));
        if !has_english(&codes) && tongues(&codes).is_empty() {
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
            "{id}\t{title}\t{subtitle}\t{}\t{}\t{}\t{codes}",
            clean(rec.get(5).unwrap_or("")),
            clean(rec.get(6).unwrap_or("")),
            clean(rec.get(8).unwrap_or("")),
        );
        n += 1;
    }
    (out, n)
}

/// Whether a list of so many books can be the catalog. Libraries grow, so
/// one that has lost half its books since last time has not come whole.
fn likely(books: usize, had: usize) -> bool {
    books >= 1000.max(had / 2)
}

/// Marks when a newer catalog was last sent for in vain.
fn asked() -> PathBuf {
    paths::catalog().with_extension("asked")
}

/// How long ago a file was written.
fn age(path: PathBuf) -> Option<Duration> {
    std::fs::metadata(path).ok()?.modified().ok()?.elapsed().ok()
}

/// True when a copy this old, or of the old form, should be replaced, and
/// nobody has tried to lately.
fn due(old_form: bool, age: Option<Duration>, asked: Option<Duration>) -> bool {
    (old_form || age.is_some_and(|a| a > KEEPS)) && asked.is_none_or(|a| a > LATER)
}

impl Card {
    /// The language it is in, when that is not English.
    pub fn foreign(&self) -> &str {
        if self.english { "" } else { &self.tongue }
    }

    fn read(line: &str) -> Option<Card> {
        let mut f = line.split('\t');
        let id = f.next()?.parse::<u32>().ok()?;
        let mut next = || f.next().unwrap_or("");
        let (title, subtitle, authors, subjects, shelves) = (next(), next(), next(), next(), next());
        // Lines from before there were other languages say nothing of any.
        let codes = f.next().unwrap_or("en");
        let mut words = String::with_capacity(line.len() + 4);
        for part in [title, subtitle] {
            words.push(' ');
            fold_into(part, &mut words);
        }
        let by = words.len();
        words.push(' ');
        fold_into(authors, &mut words);
        let about = words.len();
        for part in [subjects, shelves] {
            words.push(' ');
            fold_into(part, &mut words);
        }
        Some(Card {
            id,
            title: title.to_string(),
            subtitle: subtitle.to_string(),
            authors: authors.to_string(),
            subjects: subjects.to_string(),
            english: has_english(codes),
            tongue: tongues(codes),
            words,
            by,
            about,
            canon: shelves.contains("Best Books Ever") || shelves.contains("Harvard Classics"),
        })
    }

    /// What finding a word on it is worth, or nothing if it is not there.
    /// Titles and authors count for more than subjects, and the start of a
    /// word for more than its middle.
    fn worth(&self, word: &str) -> i32 {
        // Asking whether it is there at all is a good deal quicker than
        // asking where, and on most cards it is not.
        if !self.words.contains(word) {
            return 0;
        }
        let Some(p) = self.words.find(word) else { return 0 };
        let starts = i32::from(self.words.as_bytes()[p - 1] == b' ');
        if p < self.by {
            4 + 3 * starts
        } else if p < self.about {
            3 + 3 * starts
        } else {
            1
        }
    }
}

impl Catalog {
    pub fn exists() -> bool {
        paths::catalog().exists()
    }

    /// Sends for the catalog, files a slimmed copy of it, and opens that.
    pub fn fetch() -> Result<Catalog, String> {
        let gz = net::get(FEED, 300 << 20)?;
        let mut csv_bytes = Vec::new();
        flate2::read::GzDecoder::new(&gz[..])
            .read_to_end(&mut csv_bytes)
            .map_err(|e| e.to_string())?;
        let (text, n) = slim(&csv_bytes);
        let had = std::fs::read(paths::catalog()).map_or(0, |b| b.split(|c| *c == b'\n').count());
        if !likely(n, had) {
            return Err("the catalog arrived, but it did not look like a catalog".into());
        }
        paths::write_atomic(&paths::catalog(), text.as_bytes()).map_err(|e| e.to_string())?;
        Catalog::read(&text)
    }

    /// True when the copy on the disk has been there long enough to send
    /// for another.
    pub fn stale(&self) -> bool {
        due(self.old_form, age(paths::catalog()), age(asked()))
    }

    /// Sends for a newer copy. When there is none to be had, leaves word
    /// that it was asked for, so that it is not asked for again today.
    pub fn renew() -> Result<Catalog, String> {
        let new = Catalog::fetch();
        let _ = match new {
            Ok(_) => std::fs::remove_file(asked()),
            Err(_) => std::fs::write(asked(), b""),
        };
        new
    }

    pub fn load() -> Result<Catalog, String> {
        Catalog::read(&std::fs::read_to_string(paths::catalog()).map_err(|e| e.to_string())?)
    }

    pub fn read(text: &str) -> Result<Catalog, String> {
        let mut cards = Vec::with_capacity(90_000);
        cards.extend(text.lines().filter_map(Card::read));
        if cards.is_empty() {
            return Err("the catalog is empty".into());
        }
        let old_form = text.lines().next().is_some_and(|l| l.split('\t').count() < 7);
        Ok(Catalog { cards, old_form })
    }

    /// Every word you type has to be somewhere on the card, or name the
    /// language the book is in.
    pub fn search(&self, query: &str, limit: usize) -> Vec<usize> {
        let folded = fold(query);
        let mut tokens: Vec<&str> = folded.split_whitespace().collect();
        if tokens.is_empty() {
            return Vec::new();
        }
        let whole = folded.trim();
        // English goes without saying, unless it is said: "hugo in english".
        let within = tokens.contains(&"in");
        let speaks = |tongue: &str, english: bool, t: &str| names(tongue, t) || (english && within && t == "english");
        let tongue = |t: &&str| TONGUES.iter().any(|(_, name)| names(name, t)) || speaks("", true, t);
        let abroad = tokens.iter().any(tongue);
        // "balzac in french" is "french balzac".
        if abroad {
            tokens.retain(|t| *t != "in");
        }
        let alone = tokens.iter().all(tongue);
        // The longest word is on the fewest cards, so it is looked for first.
        tokens.sort_by_key(|t| std::cmp::Reverse(t.len()));
        let mut hits: Vec<(i32, usize)> = Vec::new();
        'cards: for (i, c) in self.cards.iter().enumerate() {
            let mut score = 0i32;
            // How many of the words name its language, and where on the card
            // the others are.
            let mut spoken = 0;
            let (mut titled, mut signed, mut loose) = (false, false, false);
            for t in &tokens {
                let worth = c.worth(t);
                if worth <= 1 && abroad && speaks(&c.tongue, c.english, t) {
                    spoken += 1;
                    continue;
                }
                if worth == 0 {
                    continue 'cards;
                }
                score += worth;
                match worth {
                    1 => loose = true,
                    3 | 6 => signed = true,
                    _ => titled = true,
                }
            }
            // "french balzac" asks for Balzac in French, and "french
            // revolution" does not ask for French, though a book in it may
            // do. "chinese poetry" is about the poetry, so there the
            // language counts for no more than a subject does.
            let asked = spoken > 0 && (titled || signed) && !loose;
            score += match (asked, titled) {
                (true, false) => 9 * spoken,
                (true, true) => 5 * spoken,
                _ => spoken,
            };
            // Of two editions as good as each other, the one in English is
            // the better, unless a language was asked for.
            if c.english && !abroad {
                score += 2;
            }
            if c.english || asked {
                if c.canon {
                    score += 3;
                }
                if c.words[1..].starts_with(whole) && fold(&c.title).trim() == whole {
                    score += 12;
                }
            }
            hits.push((score, i));
        }
        hits.sort_by(|a, b| {
            let (ca, cb) = (&self.cards[a.1], &self.cards[b.1]);
            b.0.cmp(&a.0)
                .then_with(|| cb.english.cmp(&ca.english))
                .then_with(|| ca.title.len().cmp(&cb.title.len()))
                .then_with(|| ca.id.cmp(&cb.id))
        });
        let hits = hits.into_iter().map(|h| h.1);
        if !alone {
            return hits.take(limit).collect();
        }
        // A language by itself may ask for books in it or for books about
        // it, so they are dealt by turns. "in french" only means the one.
        // The first that the library took in are the best known.
        let all = |i: &usize| tokens.iter().all(|t| speaks(&self.cards[*i].tongue, self.cards[*i].english, t));
        let (mut inside, about): (Vec<usize>, Vec<usize>) = hits.partition(all);
        inside.sort_by_key(|&i| (!self.cards[i].canon, self.cards[i].id));
        let turns = inside.len().max(about.len());
        let (inside, about) = (inside.into_iter().map(Some), about.into_iter().map(Some));
        let both: Vec<usize> = if within {
            inside.chain(about).flatten().collect()
        } else {
            let (inside, about) = (inside.chain(std::iter::repeat(None)), about.chain(std::iter::repeat(None)));
            about.zip(inside).take(turns).flat_map(|(a, i)| [a, i]).flatten().collect()
        };
        both.into_iter().take(limit).collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: &str = "\
Text#,Type,Issued,Title,Language,Authors,Subjects,LoCC,Bookshelves
1342,Text,1998-06-01,Pride and Prejudice,en,\"Austen, Jane, 1775-1817\",Courtship -- Fiction,PR,Best Books Ever Listings
2650,Text,2001-05-01,\"Du côté de chez Swann
À la recherche du temps perdu\",fr,\"Proust, Marcel, 1871-1922\",France -- Fiction,PQ,
25,Text,2001-05-01,A First Latin Reader,en; la,\"Nutting, H. C.\",Latin language,PA,
26,Text,2001-05-01,Biqorah,he,,,,
27,Sound,2001-05-01,A Song,en,,,,
";

    fn line(id: u32, title: &str, by: &str, about: &str, codes: &str) -> String {
        format!("{id}\t{title}\t\t{by}\t{about}\t\t{codes}\n")
    }

    fn found(cat: &Catalog, query: &str) -> Vec<u32> {
        cat.search(query, 300).into_iter().map(|i| cat.cards[i].id).collect()
    }

    #[test]
    fn keeps_every_language_it_can_show() {
        let (text, n) = slim(FEED.as_bytes());
        assert_eq!(n, 3);
        let cat = Catalog::read(&text).unwrap();
        assert!(!cat.old_form);
        let said: Vec<(u32, &str)> = cat.cards.iter().map(|c| (c.id, c.foreign())).collect();
        assert_eq!(said, [(1342, ""), (2650, "French"), (25, "")]);
        assert_eq!(cat.cards[1].subtitle, "À la recherche du temps perdu");
    }

    #[test]
    fn a_catalog_from_before_still_opens() {
        let cat = Catalog::read("1342\tPride and Prejudice\t\tAusten, Jane, 1775-1817\tCourtship\tNovels\n").unwrap();
        assert!(cat.old_form);
        assert_eq!(cat.cards[0].foreign(), "");
        assert_eq!(found(&cat, "austen pride"), [1342]);
        assert_eq!(found(&cat, "novels"), [1342]);
        assert!(Catalog::read("").is_err());
    }

    #[test]
    fn a_language_can_be_asked_for() {
        let balzac = "Balzac, Honoré de, 1799-1850";
        let text = line(1, "Father Goriot", balzac, "French fiction -- Translations", "en")
            + &line(2, "Le Père Goriot", balzac, "Paris -- Fiction", "fr")
            + &line(3, "Ukko Goriot", balzac, "Paris -- Fiction", "fi")
            + &line(4, "The French at Table", "Smith, John", "Cookery", "en");
        let cat = Catalog::read(&text).unwrap();
        assert_eq!(found(&cat, "french balzac"), [2, 1]);
        assert_eq!(found(&cat, "Balzac in French"), [2, 1]);
        assert_eq!(found(&cat, "finnish goriot"), [3]);
        assert_eq!(found(&cat, "Balzac in English"), [1]);
        assert_eq!(found(&cat, "french"), [4, 2, 1]);
        assert_eq!(found(&cat, "in french"), [2, 4, 1]);
    }

    #[test]
    fn english_comes_first_when_no_language_is_asked_for() {
        let text = line(1, "Hamlet", "Shakespeare, William", "Tragedies", "fi")
            + &line(2, "Hamlet, Prince of Denmark", "Shakespeare, William", "Tragedies", "en")
            + &line(3, "The Story of Hamlet", "Lamb, Charles", "Shakespeare, William", "en");
        let cat = Catalog::read(&text).unwrap();
        assert_eq!(found(&cat, "hamlet"), [3, 2, 1]);
        assert_eq!(found(&cat, "hamlet shakespeare"), [2, 1, 3]);
    }

    #[test]
    fn a_subject_is_not_taken_for_a_language() {
        let text = line(1, "唐詩三百首", "", "Poetry", "zh")
            + &line(2, "Poetry of the Chinese", "Davis, John", "Chinese poetry", "en")
            + &line(3, "The Jade Mountain", "Bynner, Witter", "Chinese poetry -- Translations", "en");
        let cat = Catalog::read(&text).unwrap();
        assert_eq!(found(&cat, "chinese poetry"), [2, 3, 1]);
        assert_eq!(found(&cat, "唐詩"), [1]);
    }

    #[test]
    fn letters_are_found_without_their_accents() {
        assert_eq!(fold("L'Œuvre de Łódź"), " loeuvre de lodz");
        assert_eq!(fold("Ĝis la revido, ŝafo"), " gis la revido safo");
        assert_eq!(fold("ΟΔΎΣΣΕΙΑ"), fold("οδυσσεια"));
        assert_eq!(fold("Ἰλιάς"), " ιλιασ");
        assert_eq!(fold("羅生門"), " 羅生門");
    }

    #[test]
    fn a_catalog_that_came_in_half_is_not_believed() {
        assert!(likely(78_000, 0) && likely(78_000, 62_000) && likely(61_000, 62_000));
        assert!(!likely(1_300, 62_000) && !likely(40, 0));
    }

    #[test]
    fn a_catalog_is_replaced_when_it_is_old() {
        let days = |n: u64| Some(Duration::from_secs(n * 24 * 60 * 60));
        assert!(!due(false, days(29), None));
        assert!(due(false, days(31), None));
        assert!(due(true, days(0), None));
        // Having tried and failed, it waits for another day.
        assert!(!due(true, days(400), days(0)));
        assert!(due(true, days(400), days(1)));
        // A clock that has been put back is no reason to ask.
        assert!(!due(false, None, None));
    }
}
