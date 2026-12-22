use crate::net::{self, Fetched};
use image::RgbaImage;

/// Wiby keeps an index of the small, plain web: pages people made by hand
/// about whatever they cared for. This door of it leads to one of them,
/// chosen at random.
const DOOR: &str = "https://wiby.me/surprise/";

/// Goes through the door and brings back the page behind it. A page that
/// is gone only means trying the door again.
pub fn stumble() -> Result<Fetched, String> {
    let mut why = String::from("nothing turned up");
    for _ in 0..4 {
        // The door itself being shut means the network is.
        let url = door()?;
        match open(&url) {
            Ok(found) if found.bytes.len() > 200 && !found.bytes.contains(&0) => return Ok(found),
            Ok(_) => {}
            Err(e) => why = e,
        }
    }
    Err(why)
}

fn door() -> Result<String, String> {
    let found = net::fetch(DOOR, 64 << 10, 10)?;
    let text = String::from_utf8_lossy(&found.bytes);
    let to = text.split("URL=").nth(1).and_then(|rest| rest.split(['"', '\'', '>', ' ']).next()).unwrap_or("");
    join(DOOR, &to.replace("&amp;", "&")).ok_or_else(|| "the door led nowhere".into())
}

/// Fetches a page, or whatever else is kept at an address.
pub fn open(url: &str) -> Result<Fetched, String> {
    net::fetch(apart(url).0, 3 << 20, 15)
}

/// Fetches a picture and makes it ready. One that nobody has asked for in
/// a while may be a long time coming, and is waited for.
pub fn picture(url: &str) -> Option<(u32, u32, RgbaImage)> {
    art(&net::fetch(url, 2 << 20, 30).ok()?.bytes)
}

/// Reads a picture: its true size, and a copy to draw from, no larger
/// than a window could show. One that claims to be enormous is left
/// alone.
pub fn art(bytes: &[u8]) -> Option<(u32, u32, RgbaImage)> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(6000);
    limits.max_image_height = Some(6000);
    limits.max_alloc = Some(192 << 20);
    reader.limits(limits);
    let full = reader.decode().ok()?.into_rgba8();
    let (w, h) = full.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let scale = (800.0 / w as f32).min(1200.0 / h as f32);
    let small = if scale < 1.0 {
        image::imageops::thumbnail(&full, ((w as f32 * scale) as u32).max(1), ((h as f32 * scale) as u32).max(1))
    } else {
        full
    };
    Some((w, h, small))
}

/// Old pages are as often in the typewriter's alphabet as in ours.
pub fn decode(bytes: &[u8]) -> String {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘',
        '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|&b| if (0x80..0xa0).contains(&b) { HIGH[(b - 0x80) as usize] } else { b as char }).collect(),
    }
}

/// A page is a stranger's, and is on its way to a terminal. Whatever in
/// it is not for reading but for steering a screen is left behind here,
/// which every letter shown passes through.
pub fn plain(c: char) -> Option<char> {
    match c {
        '\u{a0}' => Some(' '),
        '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}' => None,
        c if c.is_control() => None,
        c => Some(c),
    }
}

/// A line of words made fit to show: nothing but letters, one space
/// between each, and not too long.
pub fn tidy(text: &str) -> String {
    let clean: String = text.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter_map(plain).collect();
    crate::paint::truncate(&clean.split_whitespace().collect::<Vec<_>>().join(" "), 120)
}

/// The site a page lives on, which stands where an author would.
pub fn site_of(url: &str) -> String {
    let host = url.split("://").nth(1).unwrap_or(url);
    let host = host.split(['/', ':', '?', '#']).next().unwrap_or(host);
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

/// True for an address on the reader's own machine or their own network.
fn near(url: &str) -> bool {
    // A page frond made is made of what strangers sent, and is trusted no
    // further than they are.
    if url.starts_with("frond:") {
        return false;
    }
    let host = url.split("://").nth(1).unwrap_or(url);
    let host = host.split(['/', '?', '#']).next().unwrap_or(host);
    let host = host.rsplit('@').next().unwrap_or(host).to_ascii_lowercase();
    let host = if host.starts_with('[') { host.split(']').next().unwrap_or("") } else { host.split(':').next().unwrap_or("") };
    let host = host.trim_start_matches('[').trim_end_matches('.');
    let part: Vec<Option<u8>> = host.split('.').map(|p| p.parse().ok()).collect();
    let numbered = match part.as_slice() {
        [Some(a), Some(b), Some(_), Some(_)] => {
            matches!((*a, *b), (0 | 10 | 127, _) | (169, 254) | (192, 168) | (172, 16..=31) | (100, 64..=127))
        }
        _ => false,
    };
    let named = host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") || host.ends_with(".internal");
    let six = host.contains(':') && (host == "::1" || host == "::" || host.starts_with("fe80:") || host.starts_with("fc") || host.starts_with("fd") || host.starts_with("::ffff:"));
    numbered || named || six || !host.contains('.') && !host.contains(':')
}

/// Whether a page may send for something on its own, as it does for its
/// pictures. A page out on the web has no business reaching into the
/// reader's own network, though the reader may follow a link there.
pub fn allowed(from: &str, to: &str) -> bool {
    !near(to) || near(from)
}

/// Writes anything at all so that it can stand in an address.
pub fn coded(s: &str) -> String {
    let one = |b: u8| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") };
    s.bytes().map(one).collect()
}

/// The same, read back, if it was written right.
pub fn decoded(s: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut rest = s.bytes();
    while let Some(b) = rest.next() {
        if b == b'%' {
            let hex = [rest.next()?, rest.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            bytes.push(b);
        }
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// An address taken apart: the page, and the place on the page.
pub fn apart(url: &str) -> (&str, Option<&str>) {
    match url.split_once('#') {
        Some((page, mark)) => (page, Some(mark)),
        None => (url, None),
    }
}

/// Where a link leads, given the page it is on. Only the web's own two
/// ways of asking are followed: a link to the post, or to a file on the
/// reader's own machine, leads nowhere here.
pub fn join(base: &str, href: &str) -> Option<String> {
    let href = href.trim().chars().filter(|c| !c.is_control()).collect::<String>().replace('\\', "/").replace(' ', "%20");
    let ours = href.starts_with("frond:") && base.starts_with("frond:");
    if href.is_empty() || href.len() > if ours { 20_000 } else { 2000 } {
        return None;
    }
    let lower = href.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Some(href);
    }
    // The pages frond makes for itself may point into books. A page from
    // anywhere else may not.
    if ours {
        return Some(href);
    }
    if let Some((scheme, _)) = href.split_once(':')
        && !scheme.is_empty()
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    {
        return None;
    }
    let (scheme, rest) = base.split_once("://")?;
    let rest = rest.split('#').next().unwrap_or(rest);
    let (host, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
    let path = if path.starts_with('/') { path } else { "/" };
    let file = path.split('?').next().unwrap_or(path);
    if let Some(rest) = href.strip_prefix("//") {
        return Some(format!("{scheme}://{rest}"));
    }
    if href.starts_with('#') {
        return Some(format!("{scheme}://{host}{path}{href}"));
    }
    if href.starts_with('?') {
        return Some(format!("{scheme}://{host}{file}{href}"));
    }
    let whole = if href.starts_with('/') { href } else { format!("{}{href}", &file[..file.rfind('/').map_or(0, |i| i + 1)]) };
    let (way, tail) = whole.split_at(whole.find(['?', '#']).unwrap_or(whole.len()));
    let parts: Vec<&str> = way.split('/').skip(1).collect();
    let mut segs: Vec<&str> = Vec::new();
    for (i, s) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        match *s {
            "." | ".." => {
                if *s == ".." {
                    segs.pop();
                }
                if last {
                    segs.push("");
                }
            }
            s => segs.push(s),
        }
    }
    Some(format!("{scheme}://{host}/{}{tail}", segs.join("/")))
}
