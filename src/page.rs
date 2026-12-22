use crate::paint::{Rgb, pal, width};
use crate::web;
use image::RgbaImage;
use scraper::node::Element;
use scraper::{ElementRef, Html, Node};
use std::collections::HashMap;
use unicode_width::UnicodeWidthChar;

/// A page was made for a screen of dots and is shown here on one of
/// letters. This many dots across and down stand behind each letter, so
/// that a page made eight hundred dots wide comes to a hundred columns.
const PX_W: usize = 8;
const PX_H: usize = 16;
/// The most rows one picture is given.
const TALLEST: usize = 80;
/// Wider than anything: the width at which no line has to turn.
const BIG: usize = 4096;
/// The most pictures sent for on one page.
const MOST_PICS: usize = 64;
/// How deep a page may nest before the rest is taken as plain words.
const DEEPEST: u16 = 300;

/// How a run of letters is to look.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Look {
    pub fg: Option<Rgb>,
    pub bold: bool,
    pub italic: bool,
    pub under: bool,
    pub strike: bool,
    pub blink: bool,
    pub dim: bool,
    pub link: Option<u16>,
}

pub struct Run {
    pub x: usize,
    pub w: usize,
    pub text: String,
    pub look: Look,
}

/// One row of a picture: which picture, at what size, and which row of it.
pub struct Tile {
    pub x: usize,
    pub w: usize,
    pub size: (usize, usize),
    pub pic: usize,
    pub row: usize,
    pub link: Option<u16>,
}

/// Words that slide by, as a marquee's do.
pub struct Slide {
    pub x: usize,
    pub w: usize,
    pub text: String,
    pub look: Look,
}

/// One row of the screen's worth of a page.
#[derive(Default)]
pub struct Row {
    pub fills: Vec<(usize, usize, Rgb)>,
    pub runs: Vec<Run>,
    pub tiles: Vec<Tile>,
    pub slide: Option<Slide>,
}

/// The first columns of a string, as many as fit in w.
fn cut(s: &str, w: usize) -> String {
    let mut used = 0;
    s.chars()
        .take_while(|c| {
            used += c.width().unwrap_or(0);
            used <= w
        })
        .collect()
}

impl Row {
    fn right(&self) -> usize {
        let runs = self.runs.iter().map(|r| r.x + r.w);
        let tiles = self.tiles.iter().map(|t| t.x + t.w);
        let fills = self.fills.iter().map(|f| f.0 + f.1);
        let slide = self.slide.iter().map(|s| s.x + s.w);
        runs.chain(tiles).chain(fills).chain(slide).max().unwrap_or(0)
    }

    fn shift(&mut self, by: usize) {
        self.runs.iter_mut().for_each(|r| r.x += by);
        self.tiles.iter_mut().for_each(|t| t.x += by);
        self.fills.iter_mut().for_each(|f| f.0 += by);
        self.slide.iter_mut().for_each(|s| s.x += by);
    }

    /// Keeps a row inside the box it was set for, so that what is too
    /// wide for one cell of a table does not run into the next.
    fn clip(&mut self, w: usize) {
        self.runs.retain(|r| r.x < w);
        for r in &mut self.runs {
            if r.x + r.w > w {
                r.text = cut(&r.text, w - r.x);
                r.w = width(&r.text);
            }
        }
        self.tiles.retain(|t| t.x < w);
        self.tiles.iter_mut().for_each(|t| t.w = t.w.min(w - t.x));
        self.fills.retain(|f| f.0 < w);
        self.fills.iter_mut().for_each(|f| f.1 = f.1.min(w - f.0));
        self.slide = self.slide.take().filter(|s| s.x < w).map(|mut s| {
            s.w = s.w.min(w - s.x);
            s
        });
    }

    fn absorb(&mut self, other: Row) {
        self.fills.extend(other.fills);
        self.runs.extend(other.runs);
        self.tiles.extend(other.tiles);
        self.slide = other.slide.or(self.slide.take());
    }

    /// The link under a column, if one is there.
    pub fn link_at(&self, x: usize) -> Option<u16> {
        let run = self.runs.iter().find(|r| r.look.link.is_some() && r.x <= x && x < r.x + r.w).and_then(|r| r.look.link);
        run.or_else(|| self.tiles.iter().find(|t| t.link.is_some() && t.x <= x && x < t.x + t.w).and_then(|t| t.link))
    }

    /// Where each link first shows on this row.
    pub fn links(&self) -> impl Iterator<Item = (usize, u16)> + '_ {
        let runs = self.runs.iter().filter_map(|r| Some((r.x, r.look.link?)));
        runs.chain(self.tiles.iter().filter_map(|t| Some((t.x, t.link?))))
    }
}

/// A picture on a page: where it is kept, what the page says of it, and
/// the picture itself once it has come.
pub struct Pic {
    pub src: Option<String>,
    pub alt: String,
    stated: (Option<usize>, Option<usize>),
    /// The page asks for all of it to be in the window at once, with so
    /// many rows left over for other things.
    pub clear: Option<usize>,
    /// Its true size in dots, and a small copy to draw from.
    pub real: Option<(u32, u32, RgbaImage)>,
    pub tried: bool,
    /// It was sent for and did not come.
    pub gone: bool,
    fits: Vec<(usize, usize, Vec<Option<Rgb>>)>,
}

/// The largest a picture can be hung in so many columns and rows with its
/// shape kept, given the shape of the cells. Rows are the coarser measure
/// of the two, so they are settled first and the columns made to suit. A
/// row more is worth having if it takes no more than a fiftieth off the
/// width.
pub fn hang(dots: (usize, usize), room: (usize, usize), shape: f32) -> (usize, usize) {
    let across = dots.0.max(1) as f32 / dots.1.max(1) as f32 / shape;
    let rows = ((room.0 as f32 / across * 1.02) as usize).clamp(1, room.1.max(1));
    ((rows as f32 * across).round().clamp(1.0, room.0.max(1) as f32) as usize, rows)
}

impl Pic {
    /// Its width and height in dots, as the page states them or as they
    /// turn out to be.
    fn dots(&self) -> Option<(usize, usize)> {
        let real = self.real.as_ref().map(|(w, h, _)| (*w as usize, *h as usize));
        Some(match (self.stated, real) {
            ((Some(w), Some(h)), _) => (w, h),
            ((Some(w), None), Some((rw, rh))) => (w, rh * w / rw.max(1)),
            ((None, Some(h)), Some((rw, rh))) => (rw * h / rh.max(1), h),
            ((None, None), Some(real)) => real,
            _ => return None,
        })
    }

    /// The columns and rows it takes, once enough is known to say.
    fn size(&self, sharp: Option<f32>) -> Option<(usize, usize)> {
        let (w, h) = self.dots()?;
        // Shown as itself, a picture is as many rows tall as the shape
        // of the terminal's own cells makes it.
        let wide = w.div_ceil(PX_W);
        let tall = match sharp {
            Some(shape) => (h as f32 * shape / PX_W as f32).ceil() as usize,
            None => h.div_ceil(PX_H),
        };
        // One too tall to take in is made smaller, and keeps its shape.
        let wide = if tall > TALLEST { wide * TALLEST / tall } else { wide };
        Some((wide.clamp(1, 400), tall.clamp(1, TALLEST)))
    }

    /// Makes the picture ready at a size: two dots to a row and two to a
    /// column, each the colour of the patch of picture behind it.
    fn fit(&mut self, w: usize, h: usize) {
        let Some((_, _, small)) = &self.real else { return };
        if self.fits.iter().any(|f| (f.0, f.1) == (w, h)) {
            return;
        }
        let made = image::imageops::resize(small, (w * 2) as u32, (h * 2) as u32, image::imageops::FilterType::Triangle);
        let dots = made.pixels().map(|p| (p.0[3] >= 96).then_some((p.0[0], p.0[1], p.0[2]))).collect();
        if self.fits.len() >= 4 {
            self.fits.remove(0);
        }
        self.fits.push((w, h, dots));
    }

    pub fn fitted(&self, w: usize, h: usize) -> Option<&[Option<Rgb>]> {
        self.fits.iter().find(|f| (f.0, f.1) == (w, h)).map(|f| f.2.as_slice())
    }
}

/// Where a link leads: as it is shown along the bottom, and as it is
/// followed, when it leads anywhere frond can go.
pub struct Link {
    pub shown: String,
    pub to: Option<String>,
}

/// A page set for a window of some width.
pub struct Laid {
    pub rows: Vec<Row>,
    pub links: Vec<Link>,
    pub anchors: Vec<(String, usize)>,
    /// Something on it moves, so it wants drawing again and again.
    pub lively: bool,
    pub width: usize,
}

impl Laid {
    /// The first run of prose from some row down, or failing that from
    /// the top: old pages are full of menus and counters, which say
    /// nothing.
    pub fn gist(&self, from: usize) -> String {
        let lines = self.text();
        let says = |l: &str| l.chars().filter(|c| c.is_alphabetic() || *c == ' ').count() * 10 >= l.chars().count() * 8;
        let prose = |l: &String| l.trim().chars().count() >= 40 && !l.contains('▒') && says(l.trim());
        // The page may be shorter than it was, now that its pictures are gone.
        let from = from.min(lines.len());
        let start = (from..lines.len()).chain(0..from).find(|&i| prose(&lines[i]));
        let Some(start) = start else { return String::new() };
        let run = lines[start..].iter().take_while(|l| !l.trim().is_empty() && !l.contains('▒')).take(12);
        crate::book::short(&run.map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join(" "))
    }

    /// The page as plain lines, for looking at how it was set.
    pub fn text(&self) -> Vec<String> {
        let line = |row: &Row| {
            let mut out: Vec<char> = Vec::new();
            let mut place = |x: usize, s: &str| {
                for (i, c) in s.chars().enumerate() {
                    if out.len() <= x + i {
                        out.resize(x + i + 1, ' ');
                    }
                    out[x + i] = c;
                }
            };
            row.tiles.iter().for_each(|t| place(t.x, &"▒".repeat(t.w)));
            row.slide.iter().for_each(|s| place(s.x, &s.text));
            row.runs.iter().for_each(|r| place(r.x, &r.text));
            out.into_iter().collect::<String>().trim_end().to_string()
        };
        self.rows.iter().map(line).collect()
    }
}

/// The colours a page is shown in.
pub struct Tones {
    pub bg: Rgb,
    pub ink: Rgb,
    pub link: Rgb,
    pub seen: Rgb,
    pub dim: Rgb,
}

/// A page from the web, as it came.
pub struct Doc {
    html: Html,
    pub url: String,
    base: String,
    pub title: String,
    /// Who made the thing a page is about, on the pages frond sets itself.
    pub by: Option<String>,
    /// The page as text, for keeping.
    pub source: String,
    /// The page chose colours of its own, and is shown in them.
    own: bool,
    wall: bool,
    paper: Option<Rgb>,
    ink: Option<Rgb>,
    link: Option<Rgb>,
    seen: Option<Rgb>,
    pub pics: Vec<Pic>,
    pic_at: HashMap<usize, usize>,
    /// The terminal can show pictures as themselves, in cells of this
    /// shape, width over height. Otherwise they are made of blocks.
    pub sharp: Option<f32>,
    /// Where the page sends its visitors on to, if it does.
    pub refresh: Option<String>,
    /// Which showing of a page this is, so that pictures find their way.
    pub serial: u64,
    /// How many rows of the page the window shows. Until told, the window
    /// is taken for an ordinary one.
    pub view: usize,
    /// The page asks to stand in the middle of the window, top to bottom,
    /// when there is room to spare.
    midway: bool,
}

fn key(el: &ElementRef) -> usize {
    el.value() as *const Element as usize
}

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

const NAMES: &str = "black:000000 white:ffffff red:ff0000 lime:00ff00 blue:0000ff yellow:ffff00 cyan:00ffff aqua:00ffff \
magenta:ff00ff fuchsia:ff00ff silver:c0c0c0 gray:808080 grey:808080 maroon:800000 olive:808000 green:008000 \
purple:800080 teal:008080 navy:000080 orange:ffa500 pink:ffc0cb brown:a52a2a gold:ffd700 darkblue:00008b \
darkgreen:006400 darkred:8b0000 lightblue:add8e6 lightgreen:90ee90 lightgrey:d3d3d3 lightgray:d3d3d3 \
darkgray:a9a9a9 darkgrey:a9a9a9 beige:f5f5dc ivory:fffff0 tan:d2b48c khaki:f0e68c violet:ee82ee indigo:4b0082 \
crimson:dc143c coral:ff7f50 salmon:fa8072 turquoise:40e0d0 skyblue:87ceeb royalblue:4169e1 midnightblue:191970 \
firebrick:b22222 chocolate:d2691e wheat:f5deb3 lavender:e6e6fa plum:dda0dd orchid:da70d6 hotpink:ff69b4 \
tomato:ff6347 limegreen:32cd32 forestgreen:228b22 seagreen:2e8b57 steelblue:4682b4 slategray:708090 \
slategrey:708090 dimgray:696969 dimgrey:696969 gainsboro:dcdcdc whitesmoke:f5f5f5 lightyellow:ffffe0 \
cornsilk:fff8dc linen:faf0e6 aliceblue:f0f8ff azure:f0ffff honeydew:f0fff0 mintcream:f5fffa snow:fffafa \
yellowgreen:9acd32 darkorange:ff8c00 orangered:ff4500 goldenrod:daa520 sienna:a0522d peru:cd853f \
darkviolet:9400d3 blueviolet:8a2be2 mediumblue:0000cd dodgerblue:1e90ff deepskyblue:00bfff \
cornflowerblue:6495ed cadetblue:5f9ea0 darkcyan:008b8b lightcyan:e0ffff darkmagenta:8b008b deeppink:ff1493 \
lightpink:ffb6c1 antiquewhite:faebd7 bisque:ffe4c4 peachpuff:ffdab9 navajowhite:ffdead moccasin:ffe4b5 \
papayawhip:ffefd5 blanchedalmond:ffebcd mistyrose:ffe4e1 lemonchiffon:fffacd palegreen:98fb98 \
springgreen:00ff7f chartreuse:7fff00 lawngreen:7cfc00 greenyellow:adff2f darkolivegreen:556b2f \
olivedrab:6b8e23 darkseagreen:8fbc8f mediumseagreen:3cb371 lightseagreen:20b2aa aquamarine:7fffd4 \
paleturquoise:afeeee powderblue:b0e0e6 lightsteelblue:b0c4de lightskyblue:87cefa slateblue:6a5acd \
darkslateblue:483d8b mediumpurple:9370db thistle:d8bfd8 rosybrown:bc8f8f indianred:cd5c5c \
darkslategray:2f4f4f darkslategrey:2f4f4f lightslategray:778899 darkkhaki:bdb76b palegoldenrod:eee8aa \
saddlebrown:8b4513 burlywood:deb887 sandybrown:f4a460 darksalmon:e9967a lightsalmon:ffa07a lightcoral:f08080 \
palevioletred:db7093 mediumvioletred:c71585 mediumorchid:ba55d3 darkorchid:9932cc seashell:fff5ee \
oldlace:fdf5e6 floralwhite:fffaf0 ghostwhite:f8f8ff lavenderblush:fff0f5";

fn hex(h: &str) -> Option<Rgb> {
    if !h.is_ascii() {
        return None;
    }
    let v = |i: usize, n: usize| u8::from_str_radix(&h[i..i + n], 16).ok();
    match h.len() {
        6 => Some((v(0, 2)?, v(2, 2)?, v(4, 2)?)),
        3 => Some((v(0, 1)? * 17, v(1, 1)? * 17, v(2, 1)? * 17)),
        _ => None,
    }
}

fn named(s: &str) -> Option<Rgb> {
    NAMES.split(' ').filter_map(|pair| pair.split_once(':')).find(|(n, _)| *n == s).and_then(|(_, h)| hex(h))
}

/// The inks a page may ask for that are frond's own, and change with the
/// lamp. One that asks for no others stays on frond's paper.
fn ours(s: &str) -> Option<Rgb> {
    match s {
        "rubric" => Some(pal().rubric),
        "dim" => Some(pal().dim),
        _ => None,
    }
}

/// A colour as a page's own marks give it: by name, or in sixes, with
/// the sign in front or without.
fn colour(s: &str) -> Option<Rgb> {
    let s = s.trim().to_ascii_lowercase();
    ours(&s).or_else(|| named(&s)).or_else(|| hex(s.strip_prefix('#').unwrap_or(&s)))
}

/// A colour out of a line of style, which may say other things besides.
fn css_colour(v: &str) -> Option<Rgb> {
    if let Some(at) = v.find("rgb") {
        let inside = v[at..].split_once('(')?.1.split(')').next()?;
        let mut n = inside.split([',', ' ', '/']).filter(|s| !s.is_empty()).map(|s| s.trim().parse::<f32>().ok());
        let mut one = || n.next().flatten().map(|x| x.clamp(0.0, 255.0) as u8);
        return Some((one()?, one()?, one()?));
    }
    v.split_whitespace().find_map(|t| match t.strip_prefix('#') {
        Some(h) => hex(h),
        None => named(t),
    })
}

/// The things a line of style says, each with what it says of it.
fn decls(s: &str) -> Vec<(String, String)> {
    s.split(';')
        .filter_map(|d| d.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_ascii_lowercase()))
        .collect()
}

/// How many rows a picture leaves clear when its style says it may be as
/// tall as the window less so many lines: calc(100vh - 8em).
fn cleared(style: &str) -> Option<usize> {
    let (_, tall) = decls(style).into_iter().find(|(k, _)| k == "max-height")?;
    let less = tall.strip_prefix("calc(100vh")?.trim().strip_prefix('-')?;
    less.trim().trim_end_matches(')').trim_end_matches("em").parse().ok()
}

/// The rules of a style sheet: whom each is for, and what it says.
fn rules(css: &str) -> Vec<(String, String)> {
    let mut plain = String::new();
    let mut rest = css;
    while let Some(at) = rest.find("/*") {
        plain.push_str(&rest[..at]);
        rest = rest[at..].find("*/").map_or("", |end| &rest[at + end + 2..]);
    }
    plain.push_str(rest);
    let mut out = Vec::new();
    let mut rest = plain.as_str();
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else { break };
        let whom = rest[..open].trim().trim_start_matches("<!--").trim();
        out.push((whom.to_string(), rest[open + 1..open + close].to_string()));
        rest = &rest[open + close + 1..];
    }
    out
}

/// How bright a colour is, from 0 to 255.
fn light(c: Rgb) -> u32 {
    (299 * c.0 as u32 + 587 * c.1 as u32 + 114 * c.2 as u32) / 1000
}

pub fn mix(a: Rgb, b: Rgb, part: u32) -> Rgb {
    let m = |x: u8, y: u8| ((x as u32 * (4 - part) + y as u32 * part) / 4) as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// A colour for letters that can be told from what they stand on: the
/// colour asked for if it will do, and otherwise as much nearer to white
/// or to black as it takes.
pub fn legible(fg: Rgb, bg: Rgb) -> Rgb {
    let toward = if light(bg) > 128 { (0, 0, 0) } else { (255, 255, 255) };
    (0..=4).map(|part| mix(fg, toward, part)).find(|c| light(*c).abs_diff(light(bg)) >= 45).unwrap_or(toward)
}

impl Doc {
    /// Makes a page of whatever came: a page, a picture on its own, or
    /// plain words. Anything else is not for showing.
    pub fn read(url: &str, bytes: &[u8]) -> Option<Doc> {
        if image::guess_format(bytes).is_ok() {
            let art = web::art(bytes)?;
            let name = url.rsplit('/').next().unwrap_or(url);
            let page = format!("<html><head><title>{}</title></head><body><img src=\"{}\"></body></html>", esc(name), esc(url));
            let mut doc = Doc::parse(url, page);
            if let Some(p) = doc.pics.first_mut() {
                p.real = Some(art);
                p.tried = true;
            }
            return Some(doc);
        }
        if bytes.iter().take(2000).any(|&b| b == 0) {
            return None;
        }
        let text = web::decode(bytes);
        let head = text.chars().take(6000).collect::<String>().to_ascii_lowercase();
        const MARKS: [&str; 14] = [
            "<html", "<body", "<head", "<p", "<br", "<div", "<table", "<h1", "<h2", "<a ", "<pre", "<center", "<frameset",
            "<!doctype",
        ];
        let marked = MARKS.iter().any(|t| head.contains(t));
        Some(Doc::parse(url, if marked { text } else { format!("<html><body><pre>{}</pre></body></html>", esc(&text)) }))
    }

    pub fn parse(url: &str, source: String) -> Doc {
        let html = Html::parse_document(&source);
        let mut title = String::new();
        let mut base = url.to_string();
        let (mut paper, mut ink, mut link, mut seen) = (None, None, None, None);
        let (mut own, mut wall, mut midway) = (false, false, false);
        let (mut refresh, mut by) = (None, None);
        let mut pics: Vec<Pic> = Vec::new();
        let mut pic_at = HashMap::new();
        for el in html.root_element().descendants().filter_map(ElementRef::wrap) {
            let v = el.value();
            match v.name() {
                "title" if title.is_empty() => title = web::tidy(&el.text().collect::<String>()),
                "base" => {
                    if let Some(to) = v.attr("href").and_then(|h| web::join(url, h)) {
                        base = to;
                    }
                }
                "body" => {
                    paper = v.attr("bgcolor").and_then(colour).or(paper);
                    ink = v.attr("text").and_then(colour).or(ink);
                    link = v.attr("link").and_then(colour).or(link);
                    seen = v.attr("vlink").and_then(colour).or(seen);
                    wall |= v.attr("background").is_some();
                    for (k, val) in v.attr("style").map(decls).unwrap_or_default() {
                        match k.as_str() {
                            "color" => ink = css_colour(&val).or(ink),
                            "background" | "background-color" => {
                                paper = css_colour(&val).or(paper);
                                wall |= val.contains("url(");
                            }
                            "align-content" => midway = val == "center",
                            _ => {}
                        }
                    }
                }
                "meta" if v.attr("http-equiv").is_some_and(|h| h.eq_ignore_ascii_case("refresh")) => {
                    let c = v.attr("content").unwrap_or("");
                    let wait = c.split(';').next().and_then(|n| n.trim().parse::<f32>().ok()).unwrap_or(99.0);
                    if let (true, Some(at)) = (wait <= 5.0, c.to_ascii_lowercase().find("url=")) {
                        let to = c[at + 4..].trim().trim_matches(['"', '\'']);
                        refresh = web::join(&base, to).filter(|to| web::apart(to).0 != web::apart(url).0 && web::allowed(url, to));
                    }
                }
                "meta" if v.attr("name") == Some("by") => by = v.attr("content").map(web::tidy).filter(|s| !s.is_empty()),
                "style" => {
                    let css = el.text().collect::<String>();
                    for (whom, says) in rules(&css) {
                        for one in whom.split(',').map(|s| s.trim().to_ascii_lowercase()) {
                            for (k, val) in decls(&says) {
                                let c = css_colour(&val);
                                match (one.as_str(), k.as_str()) {
                                    ("body" | "html", "color") => ink = c.or(ink),
                                    ("body" | "html", "background" | "background-color") => {
                                        paper = c.or(paper);
                                        wall |= val.contains("url(");
                                    }
                                    ("a" | "a:link", "color") => link = c.or(link),
                                    ("a:visited", "color") => seen = c.or(seen),
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                "img" if pics.len() < MOST_PICS => {
                    let src = v.attr("src").and_then(|s| web::join(&base, s)).filter(|to| web::allowed(url, to));
                    let px = |a: &str| v.attr(a).and_then(|s| s.trim().trim_end_matches("px").parse::<usize>().ok());
                    pic_at.insert(key(&el), pics.len());
                    pics.push(Pic {
                        tried: src.is_none(),
                        gone: src.is_none(),
                        src,
                        alt: web::tidy(v.attr("alt").or(v.attr("title")).unwrap_or("")),
                        stated: (px("width"), px("height")),
                        clear: v.attr("style").and_then(cleared),
                        real: None,
                        fits: Vec::new(),
                    });
                }
                _ => {}
            }
            let styled = |s: &str| {
                let s = s.to_ascii_lowercase();
                s.contains("color") || s.contains("background")
            };
            own |= v.attr("bgcolor").is_some() || v.attr("color").is_some_and(|c| ours(c).is_none()) || v.attr("style").is_some_and(styled);
        }
        own |= paper.is_some() || ink.is_some() || link.is_some() || wall;
        if title.is_empty() {
            title = web::site_of(url);
        }
        Doc { html, url: url.to_string(), base, title, by, source, own, wall, paper, ink, link, seen, pics, pic_at, sharp: None, refresh, serial: 0, view: 22, midway }
    }

    /// A page that chose its colours is shown in them, with the web's own
    /// for whatever it left unsaid. One that chose none is shown on
    /// frond's paper.
    pub fn tones(&self) -> Tones {
        let p = pal();
        if !self.own {
            return Tones { bg: p.paper, ink: p.ink, link: p.link, seen: p.seen, dim: p.faint };
        }
        let ink = self.ink.unwrap_or((0, 0, 0));
        // A page papered with a picture was written to be read on it.
        let bg = self.paper.unwrap_or(if self.wall && light(ink) > 140 { (0, 0, 0) } else { (255, 255, 255) });
        let ink = legible(ink, bg);
        Tones { bg, ink, link: self.link.unwrap_or((0, 0, 238)), seen: self.seen.unwrap_or((85, 26, 139)), dim: mix(ink, bg, 2) }
    }

    /// The pictures not yet sent for, each with where it is kept. One
    /// used many times over, as a bullet is, is sent for once.
    pub fn wanted(&mut self) -> Vec<(usize, String)> {
        let mut out: Vec<(usize, String)> = Vec::new();
        for (i, p) in self.pics.iter_mut().enumerate() {
            if let (false, None, Some(src)) = (p.tried, &p.real, &p.src) {
                if !out.iter().any(|(_, s)| s == src) {
                    out.push((i, src.clone()));
                }
                p.tried = true;
            }
        }
        out
    }

    /// A picture has come, or has not, for every place it is used.
    pub fn arrived(&mut self, ix: usize, art: Option<(u32, u32, RgbaImage)>) {
        let Some(src) = self.pics.get(ix).and_then(|p| p.src.clone()) else { return };
        for p in self.pics.iter_mut().filter(|p| p.real.is_none() && p.src.as_ref() == Some(&src)) {
            p.gone = art.is_none();
            p.real = art.clone();
        }
    }

    /// Lets go of the pictures, for a page that has been left well
    /// behind. They are sent for again if it is ever come back to.
    pub fn shed(&mut self) {
        for p in self.pics.iter_mut().filter(|p| p.src.is_some()) {
            p.real = None;
            p.fits.clear();
        }
    }

    /// Pictures that never came are asked after again when a page is
    /// come back to.
    pub fn ask_again(&mut self) {
        for p in self.pics.iter_mut().filter(|p| p.real.is_none() && p.src.is_some()) {
            (p.tried, p.gone) = (false, false);
        }
    }

    /// Sets the page for a window so many columns wide.
    pub fn lay_out(&mut self, width: usize) -> Laid {
        let Doc { html, pics, pic_at, base, sharp, view, midway, .. } = self;
        let mut cx = Cx { base, pics, pic_at, sharp: *sharp, view: *view, links: Vec::new(), link_at: HashMap::new(), memo: HashMap::new() };
        let mut f = Flow::new(false);
        let env = Env { left: 0, width: width.max(8), align: Align::Left, pre: false, look: Look::default(), depth: 0, nest: 0 };
        element(&mut cx, &mut f, html.root_element(), env);
        f.flush(&env);
        if *midway {
            f.stand(*view);
        }
        Laid { rows: f.rows, links: cx.links, anchors: f.anchors, lively: f.lively, width }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Align {
    Left,
    Center,
    Right,
}

fn side(s: &str) -> Option<Align> {
    match s.trim().to_ascii_lowercase().as_str() {
        "center" | "middle" => Some(Align::Center),
        "right" => Some(Align::Right),
        "left" | "justify" => Some(Align::Left),
        _ => None,
    }
}

/// What a piece of a page is set within.
#[derive(Clone, Copy)]
struct Env {
    left: usize,
    width: usize,
    align: Align,
    pre: bool,
    look: Look,
    /// How many lists deep.
    depth: u8,
    nest: u16,
}

struct Cx<'d> {
    base: &'d str,
    pics: &'d mut Vec<Pic>,
    pic_at: &'d HashMap<usize, usize>,
    sharp: Option<f32>,
    view: usize,
    links: Vec<Link>,
    link_at: HashMap<usize, u16>,
    /// How narrow at a pinch, how narrow, and how wide each cell of a
    /// table can be, once asked.
    memo: HashMap<usize, (usize, usize, usize)>,
}

impl Cx<'_> {
    fn link(&mut self, at: usize, href: &str) -> u16 {
        if let Some(&ix) = self.link_at.get(&at) {
            return ix;
        }
        let shown: String = href.trim().chars().filter_map(web::plain).take(300).collect();
        let to = web::join(self.base, href);
        let ix = self.links.len().min(60_000) as u16;
        let shown = match &to {
            Some(to) if to.starts_with("frond:poem?") => "Opens the whole poem".to_string(),
            Some(to) if to.starts_with("frond:") => "Opens the book at these words".to_string(),
            Some(to) => to.clone(),
            None => shown,
        };
        self.links.push(Link { shown, to });
        self.link_at.insert(at, ix);
        ix
    }
}

enum Item {
    Word(String, usize, Look),
    Pic { w: usize, h: usize, pic: usize, link: Option<u16> },
}

/// A column of a page being set: the rows done, and the line in hand.
struct Flow {
    rows: Vec<Row>,
    line: Vec<Item>,
    used: usize,
    /// White space came since the last word.
    spaced: bool,
    /// Empty rows owed before the next thing, as the gap between two
    /// paragraphs is.
    gap: usize,
    any: bool,
    /// A bullet or a number waiting for its line.
    marker: Option<(usize, String, Look)>,
    held: Vec<String>,
    anchors: Vec<(String, usize)>,
    extent: usize,
    /// Only asking how wide things are, not setting them for showing.
    measuring: bool,
    /// Asking how narrow things could be made at a pinch, with the
    /// pictures made smaller and the long words broken.
    tight: bool,
    lively: bool,
}

impl Flow {
    fn new(measuring: bool) -> Flow {
        Flow {
            rows: Vec::new(),
            line: Vec::new(),
            used: 0,
            spaced: false,
            gap: 0,
            any: false,
            marker: None,
            held: Vec::new(),
            anchors: Vec::new(),
            extent: 0,
            measuring,
            tight: false,
            lively: false,
        }
    }

    fn push_row(&mut self, mut row: Row) -> usize {
        if self.any {
            for _ in 0..self.gap {
                self.rows.push(Row::default());
            }
        }
        self.gap = 0;
        self.any = true;
        if let Some((x, text, look)) = self.marker.take() {
            row.runs.insert(0, Run { x, w: width(&text), text, look });
        }
        let at = self.rows.len();
        for name in self.held.drain(..) {
            self.anchors.push((name, at));
        }
        self.extent = self.extent.max(row.right());
        self.rows.push(row);
        at
    }

    /// Pays the gap owed now, and says where the next row will fall.
    fn settle(&mut self) -> usize {
        if self.any {
            for _ in 0..self.gap {
                self.rows.push(Row::default());
            }
        }
        self.gap = 0;
        self.rows.len()
    }

    /// Puts what was set in the middle of the window. What is taller than
    /// the window has a little room left at its head and foot instead.
    fn stand(&mut self, view: usize) {
        let spare = view.checked_sub(self.rows.len());
        let above = spare.map_or(2, |s| s / 2);
        self.rows.splice(0..0, (0..above).map(|_| Row::default()));
        self.anchors.iter_mut().for_each(|a| a.1 += above);
        if spare.is_none() {
            self.rows.extend((0..above).map(|_| Row::default()));
        }
    }

    fn last_link(&self) -> Option<u16> {
        match self.line.last() {
            Some(Item::Word(_, _, look)) => look.link,
            Some(Item::Pic { link, .. }) => *link,
            None => None,
        }
    }

    /// Makes room on the line for something w wide, turning the line if
    /// it will not fit, and putting the space before it if one is owed.
    fn room(&mut self, w: usize, look: Look, env: &Env) {
        let gap = usize::from(self.spaced && !self.line.is_empty());
        if self.used + gap + w > env.width && !self.line.is_empty() {
            self.flush(env);
        } else if gap == 1 {
            let mut between = look;
            if self.last_link() != look.link {
                between.link = None;
                between.under = false;
            }
            self.line.push(Item::Word(" ".into(), 1, between));
            self.used += 1;
        }
        self.spaced = false;
    }

    fn word(&mut self, raw: &str, env: &Env) {
        let text: String = raw.chars().filter_map(web::plain).collect();
        let w = width(&text);
        if w == 0 {
            return;
        }
        let w = if self.measuring && self.tight { w.min(16) } else { w };
        // A word may change its look halfway, as whale-fishing does when
        // only the whale is bold. It still goes to the next line whole.
        let begun = self.line.iter().rposition(|i| !matches!(i, Item::Word(t, _, _) if t != " ")).map_or(0, |i| i + 1);
        let half: usize = self.line[begun..].iter().map(|i| if let Item::Word(_, w, _) = i { *w } else { 0 }).sum();
        if !self.spaced && begun > 0 && half > 0 && self.used + w > env.width && half + w <= env.width {
            let start = self.line.split_off(begun);
            self.flush(env);
            self.line = start;
            self.used = half;
        }
        self.room(w, env.look, env);
        if w > env.width && !self.measuring {
            // Too long for any line: broken where the line ends.
            let (mut piece, mut pw) = (String::new(), 0);
            for c in text.chars() {
                let cw = c.width().unwrap_or(0);
                if pw + cw > env.width && pw > 0 {
                    self.line.push(Item::Word(std::mem::take(&mut piece), pw, env.look));
                    self.used += pw;
                    self.flush(env);
                    pw = 0;
                }
                piece.push(c);
                pw += cw;
            }
            self.line.push(Item::Word(piece, pw, env.look));
            self.used += pw;
            return;
        }
        self.line.push(Item::Word(text, w, env.look));
        self.used += w;
    }

    fn text(&mut self, s: &str, env: &Env) {
        if env.pre {
            for (i, line) in s.split('\n').enumerate() {
                if i > 0 {
                    self.newline(env);
                }
                let line: String = line.replace('\t', "        ").chars().filter_map(web::plain).collect();
                let w = width(&line);
                if w > 0 {
                    self.line.push(Item::Word(line, w, env.look));
                    self.used += w;
                }
            }
            return;
        }
        let mut rest = s;
        loop {
            let cut = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
            if cut.len() != rest.len() {
                self.spaced = true;
            }
            if cut.is_empty() {
                break;
            }
            let end = cut.find(|c: char| c.is_ascii_whitespace()).unwrap_or(cut.len());
            self.word(&cut[..end], env);
            rest = &cut[end..];
        }
    }

    fn pic(&mut self, pic: usize, w: usize, h: usize, link: Option<u16>, env: &Env) {
        self.room(w, Look { link, ..Look::default() }, env);
        self.line.push(Item::Pic { w, h, pic, link });
        self.used += w;
    }

    fn newline(&mut self, env: &Env) {
        if self.line.is_empty() {
            self.push_row(Row::default());
        } else {
            self.flush(env);
        }
    }

    /// Sets the line in hand into rows. A line with a picture on it is
    /// as tall as the picture, and its words stand at the foot.
    fn flush(&mut self, env: &Env) {
        self.spaced = false;
        while matches!(self.line.last(), Some(Item::Word(t, _, _)) if t == " ") {
            self.line.pop();
        }
        if self.line.is_empty() {
            self.used = 0;
            return;
        }
        let total: usize = self.line.iter().map(|i| match i {
            Item::Word(_, w, _) => *w,
            Item::Pic { w, .. } => *w,
        }).sum();
        let spare = env.width.saturating_sub(total);
        let off = match env.align {
            _ if self.measuring => 0,
            Align::Left => 0,
            Align::Center => spare / 2,
            Align::Right => spare,
        };
        let tall = self.line.iter().map(|i| if let Item::Pic { h, .. } = i { *h } else { 1 }).max().unwrap_or(1);
        let mut rows: Vec<Row> = (0..tall).map(|_| Row::default()).collect();
        let mut x = env.left + off;
        for item in self.line.drain(..) {
            match item {
                Item::Word(text, w, look) => {
                    let runs = &mut rows[tall - 1].runs;
                    match runs.last_mut().filter(|r| r.look == look && r.x + r.w == x) {
                        Some(r) => {
                            r.text.push_str(&text);
                            r.w += w;
                        }
                        None => runs.push(Run { x, w, text, look }),
                    }
                    x += w;
                }
                Item::Pic { w, h, pic, link } => {
                    for r in 0..h {
                        rows[tall - h + r].tiles.push(Tile { x, w, size: (w, h), pic, row: r, link });
                    }
                    x += w;
                }
            }
        }
        self.used = 0;
        for row in rows {
            self.push_row(row);
        }
    }
}

/// A width as a page states it: so many dots, or so much of what there is.
fn span(s: &str, of: usize, measuring: bool) -> Option<usize> {
    let s = s.trim();
    match s.strip_suffix('%') {
        Some(part) if !measuring => Some(of * part.trim().parse::<usize>().ok()?.min(100) / 100),
        Some(_) => None,
        None => Some(s.trim_end_matches("px").parse::<usize>().ok()?.div_ceil(PX_W)),
    }
}

fn hidden(v: &Element) -> bool {
    v.attr("hidden").is_some()
        || v.attr("style").is_some_and(|s| {
            let s = s.to_ascii_lowercase().replace(' ', "");
            s.contains("display:none") || s.contains("visibility:hidden")
        })
}

/// Takes what an element says of its own looks: where its lines sit, its
/// colour, its weight. Returns what it is to stand on, if it says.
fn dress(v: &Element, env: &mut Env) -> Option<Rgb> {
    let mut bg = v.attr("bgcolor").and_then(colour);
    if let Some(a) = v.attr("align").and_then(side) {
        env.align = a;
    }
    if let Some(c) = v.attr("color").and_then(colour) {
        env.look.fg = Some(c);
    }
    for (k, val) in v.attr("style").map(decls).unwrap_or_default() {
        match k.as_str() {
            "color" => env.look.fg = css_colour(&val).or(env.look.fg),
            "background" | "background-color" => bg = css_colour(&val).or(bg),
            "text-align" => env.align = side(&val).unwrap_or(env.align),
            "font-weight" => env.look.bold = val.starts_with("bold") || val.parse::<u32>().is_ok_and(|n| n >= 600),
            "font-style" => env.look.italic = val.starts_with("italic") || val.starts_with("oblique"),
            "text-decoration" => {
                env.look.under |= val.contains("underline");
                env.look.strike |= val.contains("line-through");
                env.look.blink |= val.contains("blink");
                if val.contains("none") {
                    env.look.under = false;
                }
            }
            _ => {}
        }
    }
    bg
}

fn walk(cx: &mut Cx, f: &mut Flow, el: ElementRef, env: Env) {
    for child in el.children() {
        match child.value() {
            Node::Text(t) => f.text(t, &env),
            Node::Element(_) => {
                if let Some(ce) = ElementRef::wrap(child) {
                    element(cx, f, ce, env);
                }
            }
            _ => {}
        }
    }
}

/// A piece of a page that stands by itself, with its own lines and with
/// space above and below.
fn block(cx: &mut Cx, f: &mut Flow, el: ElementRef, env: &Env, inner: Env, gaps: (usize, usize), bg: Option<Rgb>) {
    f.flush(env);
    f.gap = f.gap.max(gaps.0);
    let start = if bg.is_some() { f.settle() } else { 0 };
    walk(cx, f, el, inner);
    f.flush(&inner);
    if let Some(bg) = bg {
        for row in &mut f.rows[start..] {
            row.fills.insert(0, (inner.left, inner.width, bg));
        }
    }
    f.gap = f.gap.max(gaps.1);
}

const UNSEEN: [&str; 27] = [
    "script", "style", "head", "title", "meta", "link", "noscript", "template", "object", "embed", "applet", "map",
    "area", "param", "source", "track", "audio", "video", "canvas", "svg", "base", "basefont", "bgsound", "noembed",
    "noframes", "option", "optgroup",
];

fn element(cx: &mut Cx, f: &mut Flow, el: ElementRef, env: Env) {
    let v = el.value();
    let name = v.name();
    if UNSEEN.contains(&name) || hidden(v) {
        return;
    }
    if env.nest > DEEPEST {
        f.text(&el.text().collect::<String>(), &env);
        return;
    }
    if let Some(id) = v.attr("id").or_else(|| v.attr("name").filter(|_| name == "a")) {
        f.held.push(id.to_string());
    }
    if name == "table" {
        return table(cx, f, el, env);
    }
    let mut inner = env;
    inner.nest += 1;
    let bg = if name == "img" { None } else { dress(v, &mut inner) };
    match name {
        "html" | "body" | "frameset" => walk(cx, f, el, inner),
        "br" => f.newline(&env),
        "wbr" => {}
        "hr" => {
            f.flush(&env);
            let w = v.attr("width").and_then(|s| span(s, env.width, f.measuring)).unwrap_or(env.width).clamp(1, env.width);
            if !f.measuring {
                let spare = env.width - w;
                let off = match v.attr("align").and_then(side) {
                    Some(Align::Left) => 0,
                    Some(Align::Right) => spare,
                    _ => spare / 2,
                };
                let look = Look { dim: inner.look.fg.is_none(), fg: inner.look.fg, ..Look::default() };
                let mut row = Row::default();
                row.runs.push(Run { x: env.left + off, w, text: "─".repeat(w), look });
                f.push_row(row);
            }
        }
        "img" => {
            let link = env.look.link;
            let ix = cx.pic_at.get(&key(&el)).copied();
            let alt = ix.map(|i| cx.pics[i].alt.clone()).unwrap_or_else(|| web::tidy(v.attr("alt").unwrap_or("")));
            let sharp = cx.sharp;
            let size = |p: &Pic| match p.clear {
                Some(rows) => Some(hang(p.dots()?, (env.width, cx.view.saturating_sub(rows).max(4)), sharp.unwrap_or(0.5))),
                None => p.size(sharp),
            };
            match ix.and_then(|i| Some((i, size(&cx.pics[i])?))) {
                // Made of blocks, a small picture that is a link is no
                // more than a smudge. It is most likely a button with a
                // word on it, and the word says more.
                Some((i, (w, h))) if sharp.is_some() || !(link.is_some() && h <= 2 && !alt.is_empty()) => {
                    let most = if f.measuring && f.tight { (w / 2).max(w.min(8)) } else { env.width };
                    let (w, h) = if w > most && (f.tight || !f.measuring) { (most, (h * most / w).max(1)) } else { (w, h) };
                    if !f.measuring && sharp.is_none() {
                        cx.pics[i].fit(w, h);
                    }
                    f.pic(i, w, h, link, &env);
                }
                // Still on its way, and nothing rides on it: no words
                // yet, which would only be taken away again.
                _ if link.is_none() && ix.is_some_and(|i| !cx.pics[i].gone) => {}
                _ => {
                    let stem = || {
                        let src = v.attr("src").unwrap_or("");
                        let file = src.rsplit('/').next().unwrap_or(src);
                        file.split('.').next().unwrap_or(file).to_string()
                    };
                    let label = if !alt.is_empty() || link.is_none() { alt } else { stem() };
                    // Words standing in for a picture keep clear of the
                    // words around them, as the picture would.
                    let mut said = env;
                    said.look.dim = link.is_none();
                    f.spaced |= !label.is_empty();
                    f.text(&label, &said);
                    f.spaced |= !label.is_empty();
                }
            }
        }
        "a" => {
            if let Some(href) = v.attr("href") {
                inner.look.link = Some(cx.link(key(&el), href));
                inner.look.under = true;
            }
            walk(cx, f, el, inner);
        }
        "frame" | "iframe" => {
            if let Some(src) = v.attr("src") {
                f.flush(&env);
                inner.look.link = Some(cx.link(key(&el), src));
                inner.look.under = true;
                f.marker = Some((env.left, "▫".into(), Look { dim: true, ..Look::default() }));
                inner.left += 2;
                inner.width = inner.width.saturating_sub(2).max(1);
                f.text(v.attr("title").or(v.attr("name")).unwrap_or(src), &inner);
                f.flush(&inner);
            }
        }
        "b" | "strong" => {
            inner.look.bold = true;
            walk(cx, f, el, inner);
        }
        "i" | "em" | "cite" | "var" | "dfn" => {
            inner.look.italic = true;
            walk(cx, f, el, inner);
        }
        "u" | "ins" => {
            inner.look.under = true;
            walk(cx, f, el, inner);
        }
        "s" | "strike" | "del" => {
            inner.look.strike = true;
            walk(cx, f, el, inner);
        }
        "blink" => {
            inner.look.blink = true;
            f.lively = true;
            walk(cx, f, el, inner);
        }
        "q" => {
            f.text("“", &inner);
            walk(cx, f, el, inner);
            f.text("”", &inner);
        }
        "p" => block(cx, f, el, &env, inner, (1, 1), bg),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            inner.look.bold = true;
            block(cx, f, el, &env, inner, (1, 1), bg);
        }
        "center" => {
            inner.align = Align::Center;
            block(cx, f, el, &env, inner, (0, 0), bg);
        }
        "address" => {
            inner.look.italic = true;
            block(cx, f, el, &env, inner, (0, 0), bg);
        }
        "div" | "section" | "article" | "main" | "header" | "footer" | "nav" | "aside" | "form" | "fieldset" | "figure"
        | "figcaption" | "details" | "summary" | "legend" | "dt" | "caption" | "thead" | "tbody" | "tfoot" | "tr" | "td"
        | "th" => block(cx, f, el, &env, inner, (0, 0), bg),
        "blockquote" | "dd" => {
            inner.left += 4;
            inner.width = inner.width.saturating_sub(if name == "dd" { 4 } else { 8 }).max(1);
            let gaps = if name == "dd" { (0, 0) } else { (1, 1) };
            block(cx, f, el, &env, inner, gaps, bg);
        }
        "dl" => block(cx, f, el, &env, inner, (1, 1), bg),
        "pre" | "xmp" | "listing" | "plaintext" => {
            inner.pre = true;
            block(cx, f, el, &env, inner, (1, 1), bg);
        }
        "ul" | "ol" | "menu" | "dir" => {
            f.flush(&env);
            let outer = usize::from(env.depth == 0);
            f.gap = f.gap.max(outer);
            let mut n = v.attr("start").and_then(|s| s.trim().parse::<usize>().ok()).unwrap_or(1);
            let gutter = if name == "ol" { 4 } else { 3 };
            inner.left += gutter;
            inner.width = inner.width.saturating_sub(gutter).max(1);
            inner.depth = inner.depth.saturating_add(1);
            for child in el.children() {
                match ElementRef::wrap(child).filter(|c| c.value().name() == "li") {
                    Some(li) => {
                        let mark = if name == "ol" { format!("{n}.") } else { ["•", "◦", "▪"][env.depth as usize % 3].to_string() };
                        n += 1;
                        item(cx, f, li, inner, mark);
                    }
                    None => match child.value() {
                        Node::Text(t) => f.text(t, &inner),
                        Node::Element(_) => {
                            if let Some(ce) = ElementRef::wrap(child) {
                                element(cx, f, ce, inner);
                            }
                        }
                        _ => {}
                    },
                }
            }
            f.flush(&inner);
            f.gap = f.gap.max(outer);
        }
        "li" => {
            f.flush(&env);
            inner.left += 3;
            inner.width = inner.width.saturating_sub(3).max(1);
            item(cx, f, el, inner, "•".into());
        }
        "marquee" => {
            f.flush(&env);
            let text = web::tidy(&el.text().collect::<String>());
            if !text.is_empty() {
                let w = if f.measuring { width(&text).min(16) } else { env.width };
                let row = Row { slide: Some(Slide { x: env.left, w, text, look: inner.look }), ..Row::default() };
                f.lively = true;
                f.push_row(row);
            }
        }
        "input" => {
            let value = v.attr("value").unwrap_or("");
            let on = v.attr("checked").is_some();
            let shown = match v.attr("type").unwrap_or("text").to_ascii_lowercase().as_str() {
                "hidden" => return,
                "submit" => format!("[ {} ]", if value.is_empty() { "Submit" } else { value }),
                "reset" => format!("[ {} ]", if value.is_empty() { "Reset" } else { value }),
                "button" => format!("[ {value} ]"),
                "image" => format!("[ {} ]", v.attr("alt").unwrap_or("Submit")),
                "file" => "[ Browse… ]".to_string(),
                "checkbox" => if on { "[x]" } else { "[ ]" }.to_string(),
                "radio" => if on { "(•)" } else { "( )" }.to_string(),
                _ => {
                    let n = v.attr("size").and_then(|s| s.trim().parse::<usize>().ok()).unwrap_or(20).clamp(3, 30);
                    format!("[{:_<n$}]", cut(value, n))
                }
            };
            f.word(&shown, &inner);
        }
        "button" => f.word(&format!("[ {} ]", web::tidy(&el.text().collect::<String>())), &inner),
        "select" => {
            let options = || el.descendants().filter_map(ElementRef::wrap).filter(|o| o.value().name() == "option");
            let first = options().find(|o| o.value().attr("selected").is_some()).or_else(|| options().next());
            let said = first.map(|o| web::tidy(&o.text().collect::<String>())).unwrap_or_default();
            f.word(&format!("[{said} ▾]"), &inner);
        }
        "textarea" => {
            let n = v.attr("cols").and_then(|s| s.trim().parse::<usize>().ok()).unwrap_or(30).clamp(3, 40);
            f.word(&format!("[{}]", "_".repeat(n)), &inner);
        }
        _ => walk(cx, f, el, inner),
    }
}

/// One thing in a list, with its bullet or its number hung beside it.
fn item(cx: &mut Cx, f: &mut Flow, li: ElementRef, mut inner: Env, mark: String) {
    f.flush(&inner);
    dress(li.value(), &mut inner);
    inner.nest += 1;
    let x = inner.left.saturating_sub(width(&mark) + 1);
    f.marker = Some((x, mark, Look::default()));
    walk(cx, f, li, inner);
    f.flush(&inner);
    if f.marker.is_some() {
        f.push_row(Row::default());
    }
}

/// How narrow a cell can be made at a pinch, how narrow it can be made
/// with everything in it left whole, and how wide it would like to be.
fn measure(cx: &mut Cx, cell: ElementRef, env: Env) -> (usize, usize, usize) {
    let at = key(&cell);
    if let Some(&known) = cx.memo.get(&at) {
        return known;
    }
    let ask = |cx: &mut Cx, width: usize, tight: bool| {
        let mut e = env;
        (e.left, e.width, e.align) = (0, width, Align::Left);
        let mut sub = Flow::new(true);
        sub.tight = tight;
        walk(cx, &mut sub, cell, e);
        sub.flush(&e);
        sub.extent
    };
    let (lo, hi) = (ask(cx, 1, false), ask(cx, BIG, false));
    let known = (ask(cx, 1, true).min(lo), lo, hi);
    cx.memo.insert(at, known);
    known
}

/// A cell of a table once set: where it stands, how wide it is, what it
/// stands on, its rows, and whether it keeps to the top of its row.
type Stood<'a> = (usize, usize, Option<Rgb>, Flow, &'a str);

/// A table: its cells side by side, each as wide as what is in it wants
/// and the window allows, as a browser sets them. Pages of the time were
/// laid out with these, a menu down one side and the matter beside it.
fn table(cx: &mut Cx, f: &mut Flow, el: ElementRef, env: Env) {
    f.flush(&env);
    let v = el.value();
    let mut inner = env;
    inner.nest += 1;
    (inner.align, inner.pre, inner.depth) = (Align::Left, false, 0);
    (inner.look.bold, inner.look.italic) = (false, false);
    let paint = |v: &Element| dress(v, &mut Env { ..inner });
    let tbg = paint(v);
    let mut trs: Vec<ElementRef> = Vec::new();
    let mut caption = None;
    for c in el.children().filter_map(ElementRef::wrap) {
        match c.value().name() {
            "tr" => trs.push(c),
            "thead" | "tbody" | "tfoot" => {
                trs.extend(c.children().filter_map(ElementRef::wrap).filter(|r| r.value().name() == "tr"))
            }
            "caption" => caption = Some(c),
            _ => {}
        }
    }
    struct Cell<'a> {
        el: ElementRef<'a>,
        col: usize,
        span: usize,
        head: bool,
    }
    let mut grid: Vec<(ElementRef, Vec<Cell>)> = Vec::new();
    // How many more rows each column is taken up for by a cell above.
    let mut taken: Vec<usize> = Vec::new();
    let mut ncols = 0;
    let mut tinted = tbg.is_some() || v.attr("border").is_some_and(|b| b.trim() != "0");
    for tr in trs {
        let mut cells = Vec::new();
        let mut col = 0;
        tinted |= paint(tr.value()).is_some();
        for c in tr.children().filter_map(ElementRef::wrap) {
            let cv = c.value();
            if !matches!(cv.name(), "td" | "th") || col >= 60 {
                continue;
            }
            while taken.get(col).is_some_and(|&k| k > 0) {
                col += 1;
            }
            let num = |a: &str, most: usize| cv.attr(a).and_then(|s| s.trim().parse::<usize>().ok()).unwrap_or(1).clamp(1, most);
            let (span, deep) = (num("colspan", 40), num("rowspan", 400));
            if taken.len() < col + span {
                taken.resize(col + span, 0);
            }
            taken[col..col + span].fill(deep);
            tinted |= paint(cv).is_some();
            cells.push(Cell { el: c, col, span, head: cv.name() == "th" });
            col += span;
        }
        ncols = ncols.max(col);
        taken.iter_mut().for_each(|k| *k = k.saturating_sub(1));
        grid.push((tr, cells));
    }
    if ncols == 0 {
        return;
    }
    // Cells that are coloured in keep their words off their edges, and
    // sit close. Plain ones are told apart by the space between.
    let (pad, gap) = if tinted { (1, 1) } else { (0, 2) };
    let (mut fl, mut lo, mut hi) = (vec![0usize; ncols], vec![0usize; ncols], vec![0usize; ncols]);
    let mut want: Vec<Option<usize>> = vec![None; ncols];
    let mut wide = Vec::new();
    for c in grid.iter().flat_map(|(_, cells)| cells) {
        let (least, a, b) = measure(cx, c.el, inner);
        let (least, a, b) = (least + 2 * pad, a + 2 * pad, b + 2 * pad);
        if c.span > 1 {
            wide.push((c.col, c.span, least, a, b));
            continue;
        }
        fl[c.col] = fl[c.col].max(least);
        lo[c.col] = lo[c.col].max(a);
        hi[c.col] = hi[c.col].max(b);
        if let Some(w) = c.el.value().attr("width").and_then(|s| span(s, env.width, f.measuring)) {
            want[c.col] = Some(want[c.col].unwrap_or(0).max(w));
        }
    }
    for c in 0..ncols {
        hi[c] = want[c].unwrap_or(hi[c]).max(lo[c]);
    }
    for (col, n, least, a, b) in wide {
        for (need, widths) in [(least, &mut fl), (a, &mut lo), (b, &mut hi)] {
            let have = widths[col..col + n].iter().sum::<usize>() + gap * (n - 1);
            let short = need.saturating_sub(have);
            for (i, w) in widths[col..col + n].iter_mut().enumerate() {
                *w += short / n + usize::from(i < short % n);
            }
        }
    }
    for c in 0..ncols {
        hi[c] = hi[c].max(lo[c]);
        fl[c] = fl[c].min(lo[c]);
    }
    let seams = gap * (ncols - 1);
    let room = env.width.saturating_sub(seams);
    let (sum_fl, sum_lo, sum_hi) = (fl.iter().sum::<usize>(), lo.iter().sum::<usize>(), hi.iter().sum::<usize>());
    let mut ws = hi.clone();
    if sum_hi <= room {
        // Room to spare. A table that states its width is stretched to it.
        let stated = v.attr("width").and_then(|s| span(s, env.width, f.measuring));
        if let Some(to) = stated.map(|t| t.min(env.width.max(sum_hi + seams)).saturating_sub(seams)).filter(|&t| t > sum_hi) {
            let free: Vec<usize> = (0..ncols).filter(|&c| want[c].is_none()).collect();
            let pool = if free.is_empty() { (0..ncols).collect() } else { free };
            let total: usize = pool.iter().map(|&c| hi[c].max(1)).sum();
            let extra = to - sum_hi;
            let mut left = extra;
            for &c in &pool {
                let add = extra * hi[c].max(1) / total;
                ws[c] += add;
                left -= add;
            }
            ws[pool[pool.len() - 1]] += left;
        }
    } else if f.measuring && sum_lo >= room {
        ws = if f.tight { fl.clone() } else { lo.clone() };
    } else if sum_lo == room || sum_fl >= room {
        ws = if sum_lo == room { lo.clone() } else { fl.clone() };
    } else if sum_lo > room {
        // Not room even for their least. The pictures give first: they
        // are made smaller, as far as it takes and no further.
        let (spare, range) = (room - sum_fl, sum_lo - sum_fl);
        ws = (0..ncols).map(|c| fl[c] + (lo[c] - fl[c]) * spare / range).collect();
        let mut left = room - ws.iter().sum::<usize>();
        for c in 0..ncols {
            if left > 0 && ws[c] < lo[c] {
                ws[c] += 1;
                left -= 1;
            }
        }
    } else {
        // Not room for all they would like. A column that states its
        // width keeps it, if the others can still be had at their least,
        // and the rest share what is left by how much each wants.
        let held = |c: usize| want[c].is_some();
        let stated: usize = (0..ncols).filter(|&c| held(c)).map(|c| hi[c]).sum();
        let least: usize = (0..ncols).filter(|&c| !held(c)).map(|c| lo[c]).sum();
        let keep = stated > 0 && stated + least <= room;
        let from: Vec<usize> = (0..ncols).map(|c| if keep && held(c) { hi[c] } else { lo[c] }).collect();
        let spare = room - from.iter().sum::<usize>();
        let range = (sum_hi - from.iter().sum::<usize>()).max(1);
        ws = (0..ncols).map(|c| from[c] + (hi[c] - from[c]) * spare / range).collect();
        let mut left = room - ws.iter().sum::<usize>();
        for c in 0..ncols {
            if left > 0 && ws[c] < hi[c] {
                ws[c] += 1;
                left -= 1;
            }
        }
    }
    // A table too wide for the window even so is taken apart, and its
    // cells set one under another.
    let stack = !f.measuring && sum_fl > room && ncols > 1;
    let mut xs = vec![0; ncols];
    for c in 1..ncols {
        xs[c] = xs[c - 1] + ws[c - 1] + gap;
    }
    let table_w = if stack { env.width } else { xs[ncols - 1] + ws[ncols - 1] };
    if f.measuring {
        // Only how wide it is was asked, and that is known by now.
        f.push_row(Row { fills: vec![(env.left, table_w, (0, 0, 0))], ..Row::default() });
        return;
    }
    let spare = env.width.saturating_sub(table_w);
    let shift = match v.attr("align").and_then(side).unwrap_or(env.align) {
        _ if f.measuring => 0,
        Align::Left => 0,
        Align::Center => spare / 2,
        Align::Right => spare,
    };
    let left = env.left + shift;
    if let Some(c) = caption {
        let mut e = inner;
        (e.left, e.width, e.align) = (left, table_w.max(1), Align::Center);
        walk(cx, f, c, e);
        f.flush(&e);
    }
    for (tr, cells) in grid {
        let trv = tr.value();
        let mut row_env = inner;
        let rbg = dress(trv, &mut row_env).or(tbg);
        let mut set: Vec<Stood> = Vec::new();
        for c in cells {
            let cv = c.el.value();
            let (x, w) = if stack { (0, env.width) } else { (xs[c.col], ws[c.col..c.col + c.span].iter().sum::<usize>() + gap * (c.span - 1)) };
            let mut ce = row_env;
            if c.head {
                (ce.look.bold, ce.align) = (true, Align::Center);
            }
            if let Some(a) = trv.attr("align").and_then(side) {
                ce.align = a;
            }
            let cbg = dress(cv, &mut ce);
            (ce.left, ce.width) = (pad, w.saturating_sub(2 * pad).max(1));
            let mut sub = Flow::new(f.measuring);
            walk(cx, &mut sub, c.el, ce);
            sub.flush(&ce);
            f.lively |= sub.lively;
            set.push((x, w, cbg, sub, cv.attr("valign").or(trv.attr("valign")).unwrap_or("middle")));
        }
        // Side by side they make one band of rows. Taken apart, each is
        // a band of its own.
        let mut bands: Vec<Vec<Stood>> = Vec::new();
        if stack {
            bands.extend(set.into_iter().map(|one| vec![one]));
        } else {
            bands.push(set);
        }
        for band in bands {
            let tall = band.iter().map(|s| s.3.rows.len()).max().unwrap_or(0);
            if tall == 0 {
                continue;
            }
            let base = f.settle();
            let mut out: Vec<Row> = (0..tall).map(|_| Row::default()).collect();
            if let Some(bg) = rbg {
                out.iter_mut().for_each(|row| row.fills.push((left, table_w, bg)));
            }
            for (x, w, bg, sub, valign) in band {
                let h = sub.rows.len();
                let off = match valign.trim().to_ascii_lowercase().as_str() {
                    "top" => 0,
                    "bottom" => tall - h,
                    _ => (tall - h) / 2,
                };
                if let Some(bg) = bg {
                    out.iter_mut().for_each(|row| row.fills.push((left + x, w, bg)));
                }
                f.anchors.extend(sub.anchors.into_iter().map(|(name, at)| (name, base + off + at)));
                for (i, mut row) in sub.rows.into_iter().enumerate() {
                    row.clip(w);
                    row.shift(left + x);
                    out[off + i].absorb(row);
                }
            }
            for row in out {
                f.push_row(row);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hangs_a_picture_as_large_as_it_will_go() {
        assert_eq!(hang((800, 800), (78, 20), 0.5), (40, 20));
        assert_eq!(hang((1600, 400), (80, 20), 0.5), (80, 10));
        assert_eq!(hang((400, 800), (3, 1), 0.5), (1, 1));
    }

    #[test]
    fn stands_in_the_middle_of_whatever_window_there_is() {
        let page = "<body style=\"align-content:center\"><a name=\"x\"></a>one<br>two</body>";
        let mut doc = Doc::parse("http://example.org/", page.into());
        for (view, above) in [(12, 5), (22, 10), (1, 2)] {
            doc.view = view;
            let laid = doc.lay_out(40);
            assert_eq!(laid.text()[above], "one");
            assert_eq!(laid.anchors[0].1, above);
        }
    }

    #[test]
    fn a_picture_keeps_clear_of_what_it_is_asked_to() {
        let page = "<img src=\"a.jpg\" width=\"800\" height=\"800\" style=\"max-height: calc(100vh - 6em)\">";
        let mut doc = Doc::parse("http://example.org/", page.into());
        for view in [16, 30] {
            doc.view = view;
            assert_eq!(doc.lay_out(98).rows.len(), view - 6);
        }
    }

    #[test]
    fn a_word_that_changes_its_look_is_not_broken() {
        let page = "<html><body>they were accustomed to the <b>whale</b>-fishing, and <i>said</i> so</body></html>";
        for width in 20..60 {
            let text = Doc::parse("frond:x", page.to_string()).lay_out(width).text().join("\n");
            assert!(text.contains("whale-fishing,"), "{width}: {text}");
            assert!(text.lines().all(|l| l.chars().count() <= width), "{width}: {text}");
        }
    }
}
