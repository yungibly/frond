use scraper::{ElementRef, Html, Node};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct St {
    pub italic: bool,
    pub bold: bool,
}

#[derive(Clone, Debug)]
pub struct Span {
    pub text: String,
    pub st: St,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Heading(u8),
    Para { indent: bool },
    /// Text whose line breaks belong to the author: verse, title pages, addresses.
    Lines,
    Pre,
    Break,
    /// An illustration. Its lines are the caption.
    Figure,
}

/// A picture as the book refers to it: a path beside the text, and the size
/// the book says it is, when it says.
#[derive(Clone, Debug)]
pub struct Fig {
    pub src: String,
    pub w: u32,
    pub h: u32,
    /// Set into a chapter heading: it opens the chapter.
    pub lead: bool,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub kind: Kind,
    pub lines: Vec<Vec<Span>>,
    pub inset: u8,
    pub center: bool,
    pub fig: Option<Fig>,
}

impl Block {
    pub fn text(&self) -> String {
        block_text(self)
    }

    /// The same, with the lines of verse kept apart.
    pub fn said(&self) -> String {
        let lines: Vec<String> = self.lines.iter().map(|l| l.iter().map(|s| s.text.as_str()).collect()).collect();
        lines.join("\n").replace('\u{a0}', " ")
    }
}

pub struct Book {
    pub blocks: Vec<Block>,
}

/// Words with everything but their letters and figures taken away, so that
/// the same words can be known again in another setting.
pub fn bare(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// How many letters and figures those would leave.
pub fn letters(s: &str) -> usize {
    s.chars().filter(|c| c.is_alphanumeric()).map(|c| c.to_lowercase().count()).sum()
}

/// Where each sentence of some words begins and ends. A stop after a
/// title or an initial is not the end of one, and a quotation mark that
/// closes goes with what it closes.
pub fn sentences(text: &str) -> Vec<std::ops::Range<usize>> {
    const SHORT: [&str; 24] = [
        "mr", "mrs", "ms", "dr", "st", "messrs", "capt", "col", "gen", "lt", "sir", "rev", "hon", "prof", "esq", "vol", "no",
        "viz", "etc", "mme", "mlle", "jr", "sr", "lat",
    ];
    let mut out = Vec::new();
    let mut from = 0;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (at, c) = chars[i];
        i += 1;
        if !matches!(c, '.' | '!' | '?' | '…') {
            continue;
        }
        while i < chars.len() && matches!(chars[i].1, '.' | '!' | '?' | '…' | '”' | '’' | '"' | '\'' | ')') {
            i += 1;
        }
        let end = chars.get(i).map_or(text.len(), |c| c.0);
        let next = text[end..].trim_start().chars().next();
        if end < text.len() && !text[end..].starts_with(char::is_whitespace) || next.is_some_and(char::is_lowercase) {
            continue;
        }
        let word = text[..at].rsplit(|c: char| !c.is_alphanumeric()).next().unwrap_or("").to_lowercase();
        if c == '.' && next.is_some() && (SHORT.contains(&word.as_str()) || word.chars().count() == 1 && word != "i") {
            continue;
        }
        out.push(from..end);
        from = end + (text[end..].len() - text[end..].trim_start().len());
    }
    if from < text.len() {
        out.push(from..text.len());
    }
    out
}

/// What a book's file says it is: its title, and its author as a library
/// would file them.
pub fn card(src: &str) -> Option<(String, String)> {
    let head = src.get(..src.len().min(200_000)).or_else(|| (0..4).find_map(|k| src.get(..200_000 - k)))?;
    let said = |name: &str| {
        let doc = &head[head.find(&format!("<meta name=\"{name}\""))?..];
        let tag = &doc[..doc.find('>')?];
        let text = tag.split("content=\"").nth(1)?.split('"').next()?;
        // Where a title runs on to another line it was marked up twice.
        let text = text.replace("&amp;#10;", ": ").replace("&amp;#13;", " ");
        let plain = Html::parse_fragment(&text).root_element().text().collect::<String>();
        Some(plain.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|s| !s.is_empty())
    };
    Some((said("dc.title")?, said("dc.creator").unwrap_or_default()))
}

#[derive(Clone, Copy, Default)]
struct Inh {
    st: St,
    inset: u8,
    center: bool,
    noindent: bool,
    poem: bool,
    upper: bool,
    /// Inside an ornament or a decorated initial.
    deco: bool,
}

#[derive(Default)]
struct Parser {
    blocks: Vec<Block>,
    stanza_of: Vec<u32>,
    cur: Vec<Vec<Span>>,
    has_content: bool,
    meta: Inh,
    heading: Option<u8>,
    stanza: u32,
    last_ws: bool,
    /// A line of the file ended here after Chinese or Japanese, and what
    /// comes next has yet to say whether that is a space.
    owed: bool,
    /// Set while inside a figure: the pictures found so far.
    fig: Option<Vec<Fig>>,
    /// Set while reading a heading whose caption went to its picture.
    cap_skip: bool,
}

/// The characters of Chinese and Japanese, which are set without spaces
/// between the words.
pub fn unspaced(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{fe30}'..='\u{fe6f}' | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}')
}

/// Decorated initials and printers' ornaments: not pictures to stop for.
fn decoish(class: &str) -> bool {
    ["drop", "initial", "letra", "firstletter", "first-letter", "ornament", "deco"].iter().any(|k| class.contains(k))
}

fn is_caption(e: &scraper::node::Element) -> bool {
    if e.name() == "figcaption" {
        return true;
    }
    let class = e.attr("class").unwrap_or("").to_ascii_lowercase();
    class.split_ascii_whitespace().any(|c| c == "pcap" || c.starts_with("caption") || c.ends_with("caption"))
}

/// A picture worth showing: one that lives beside the book and is not an
/// ornament, a decorated initial, or a scrap of inline formula.
fn usable_img(e: &scraper::node::Element) -> Option<Fig> {
    let src = e.attr("src")?.trim();
    if src.is_empty() || src.contains("://") || src.starts_with("data:") || src.starts_with('/') {
        return None;
    }
    let num = |k: &str| {
        e.attr(k)
            .map(|v| v.trim().trim_end_matches("px"))
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0)
    };
    let (w, h) = (num("width"), num("height"));
    if (w > 0 && w < 48) || (h > 0 && h < 48) {
        return None;
    }
    let class = e.attr("class").unwrap_or("").to_ascii_lowercase();
    if decoish(&class) || class.contains("inline") {
        return None;
    }
    let alt = e.attr("alt").unwrap_or("").trim();
    if !alt.is_empty() && alt.chars().count() <= 2 && alt.chars().all(char::is_alphabetic) {
        return None;
    }
    Some(Fig { src: src.to_string(), w, h, lead: false })
}

/// True when a box of several pictures gives some of them captions of
/// their own, in which case each smaller box is its own figure.
fn own_captions(el: ElementRef, all: usize) -> bool {
    el.descendants().skip(1).filter_map(ElementRef::wrap).any(|d| {
        if !matches!(d.value().name(), "div" | "figure" | "p" | "center" | "table" | "td") {
            return false;
        }
        let s = scan(d);
        s.imgs >= 1 && s.imgs < all && s.text > 0
    })
}

/// What a box holds: pictures, pictures set in the middle of a sentence,
/// letters of text, headings.
#[derive(Default)]
struct Scan {
    imgs: usize,
    inline: usize,
    text: usize,
    heads: usize,
}

fn scan(el: ElementRef) -> Scan {
    let mut s = Scan::default();
    let mut run = 0;
    fig_scan(el, &mut s, &mut run);
    s
}

fn fig_scan(el: ElementRef, s: &mut Scan, run: &mut usize) {
    for child in el.children() {
        if s.text > 500 {
            return;
        }
        match child.value() {
            Node::Text(t) => {
                let n = t.chars().filter(|c| !c.is_whitespace()).count();
                s.text += n;
                *run += n;
            }
            Node::Element(e) => {
                let name = e.name();
                if name == "img" {
                    if usable_img(e).is_some() {
                        // A picture with words before it in the same paragraph
                        // is part of the sentence, not a figure.
                        if *run > 0 { s.inline += 1 } else { s.imgs += 1 }
                    }
                    continue;
                }
                if decoish(&e.attr("class").unwrap_or("").to_ascii_lowercase()) {
                    continue;
                }
                if matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6") {
                    s.heads += 1;
                }
                let Some(ce) = ElementRef::wrap(child) else { continue };
                if matches!(name, "p" | "div" | "td" | "th" | "li" | "blockquote" | "figcaption" | "figure" | "tr" | "table" | "center") {
                    let mut inner = 0;
                    fig_scan(ce, s, &mut inner);
                } else {
                    fig_scan(ce, s, run);
                }
            }
            _ => {}
        }
    }
}

fn superscript(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '0' => '⁰',
            '1' => '¹',
            '2' => '²',
            '3' => '³',
            '4' => '⁴',
            '5' => '⁵',
            '6' => '⁶',
            '7' => '⁷',
            '8' => '⁸',
            '9' => '⁹',
            c => c,
        })
        .collect()
}

fn link_stats(el: ElementRef, in_link: bool, acc: &mut (usize, usize, usize)) {
    for child in el.children() {
        match child.value() {
            Node::Text(t) => {
                let n = t.chars().filter(|c| !c.is_whitespace()).count();
                acc.1 += n;
                if in_link {
                    acc.0 += n;
                }
            }
            Node::Element(e) => {
                let Some(ce) = ElementRef::wrap(child) else { continue };
                let is_link = e.name() == "a"
                    && (e.attr("href").is_some_and(|h| h.starts_with('#'))
                        || e.attr("class").is_some_and(|c| c.contains("pginternal")));
                if is_link && !in_link {
                    acc.2 += 1;
                }
                link_stats(ce, in_link || is_link, acc);
            }
            _ => {}
        }
    }
}

fn count_rows(el: ElementRef, rows: &mut usize, linked: &mut usize) {
    for child in el.children() {
        let Some(ce) = ElementRef::wrap(child) else { continue };
        if matches!(ce.value().name(), "tr" | "li") {
            let mut acc = (0, 0, 0);
            link_stats(ce, false, &mut acc);
            if acc.1 > 0 {
                *rows += 1;
                if acc.2 > 0 {
                    *linked += 1;
                }
            }
        } else {
            count_rows(ce, rows, linked);
        }
    }
}

/// Whether a paragraph is the book speaking, and not a printer's notice,
/// an editor's bracket, or the list of what a chapter holds that old
/// books set at its head: "First view of Japan—A mountain inn—Fleas".
fn speech(s: &str) -> bool {
    let (letters, loud) = s.chars().filter(|c| c.is_alphabetic()).fold((0, 0), |(n, up), c| (n + 1, up + usize::from(c.is_uppercase())));
    let low = s.to_lowercase();
    let long = s.chars().count();
    let dashes = s.matches('—').count() + s.matches("--").count();
    let listed = dashes >= 3 && dashes * 60 > long;
    let notice = ["transcriber", "gutenberg", "archive.org", "copyright", "first published", "all rights reserved"].iter().any(|k| low.contains(k));
    letters > 0 && loud * 3 < letters && !s.trim_start().starts_with('[') && !listed && !notice
}

/// No more words than the first screen could ever show.
pub fn short(s: &str) -> String {
    let s = s.replace('\u{a0}', " ");
    match s.char_indices().nth(700) {
        Some((i, _)) => s[..i].rsplit_once(' ').map_or(&s[..i], |(a, _)| a).to_string(),
        None => s.trim().to_string(),
    }
}

fn block_text(b: &Block) -> String {
    b.lines
        .iter()
        .flat_map(|l| l.iter())
        .map(|s| s.text.as_str())
        .collect()
}

/// What a book calls its own table of contents, in one language or another.
const CONTENTS: [&str; 22] = [
    "contents",
    "table of contents",
    "the contents",
    "list of illustrations",
    "illustrations",
    "table des matières",
    "table des chapitres",
    "inhalt",
    "inhaltsverzeichnis",
    "sisällys",
    "sisältö",
    "sisällysluettelo",
    "inhoud",
    "indice",
    "índice",
    "tartalom",
    "innehåll",
    "indhold",
    "innhold",
    "enhavo",
    "содержание",
    "περιεχομενα",
];

/// Whether lines are somebody's sentences, going on from one to the next.
/// In a list every line is a name by itself.
fn goes_on(b: &Block) -> bool {
    let lines: Vec<String> = b.lines.iter().map(|l| l.iter().map(|s| s.text.as_str()).collect::<String>()).collect();
    let on = |w: &&[String]| w[0].trim_end().ends_with(',') || w[1].trim_start().starts_with(char::is_lowercase);
    lines.len() >= 4 && lines.windows(2).filter(on).count() * 4 >= lines.len()
}

/// A book's own table of contents points at pages that no longer exist.
/// Frond keeps its own, so the printed one is set aside.
fn drop_contents(blocks: &mut Vec<Block>) {
    let mut i = 0;
    while i < blocks.len() {
        if let Kind::Heading(level) = blocks[i].kind {
            let name: String = block_text(&blocks[i])
                .to_lowercase()
                .chars()
                .filter(|c| c.is_alphabetic() || *c == ' ')
                .collect();
            if CONTENTS.contains(&name.trim()) {
                let mut j = i + 1;
                let mut prose = false;
                while j < blocks.len() {
                    match blocks[j].kind {
                        Kind::Heading(l) if l <= level => break,
                        Kind::Para { .. } if block_text(&blocks[j]).len() >= 300 => prose = true,
                        Kind::Lines if goes_on(&blocks[j]) => prose = true,
                        _ => {}
                    }
                    j += 1;
                }
                if j < blocks.len() && j - i <= 400 && !prose {
                    blocks.drain(i..j);
                    continue;
                }
            }
        }
        i += 1;
    }
    // Whatever the old contents page leaves behind: a stray label, a rule
    // with nothing on either side of it.
    blocks.retain(|b| {
        if matches!(b.kind, Kind::Heading(_) | Kind::Break | Kind::Pre | Kind::Figure) {
            return true;
        }
        let t = block_text(b);
        if t.len() > 40 {
            return true;
        }
        let name: String = t.to_lowercase().chars().filter(|c| c.is_alphabetic() || *c == ' ').collect();
        !matches!(name.trim(), "contents" | "table of contents" | "list of illustrations")
    });
    let mut k = 0;
    while k < blocks.len() {
        let stray = blocks[k].kind == Kind::Break
            && (k == 0
                || k + 1 == blocks.len()
                || matches!(blocks[k - 1].kind, Kind::Heading(_) | Kind::Break)
                || matches!(blocks[k + 1].kind, Kind::Heading(_)));
        if stray {
            blocks.remove(k);
        } else {
            k += 1;
        }
    }
}

impl Parser {
    fn push_char(&mut self, ch: char, inh: Inh) {
        if self.cur.is_empty() {
            self.cur.push(Vec::new());
        }
        if !self.has_content {
            self.meta = inh;
            self.has_content = true;
        }
        let st = if self.heading.is_some() { St::default() } else { inh.st };
        let line = self.cur.last_mut().unwrap();
        if std::mem::take(&mut self.owed)
            && !unspaced(ch)
            && let Some(sp) = line.last_mut()
        {
            sp.text.push(' ');
        }
        match line.last_mut() {
            Some(sp) if sp.st == st => sp.text.push(ch),
            _ => line.push(Span { text: ch.to_string(), st }),
        }
    }

    /// True when the white space that `rest` begins with is only where a
    /// line of the file ends in the middle of Chinese or Japanese. It would
    /// be the space between two words in any language that has them. When
    /// `rest` has no more to say, the next letter settles it.
    fn runs_on(&mut self, rest: &str) -> bool {
        let next = rest.trim_start();
        let gap = &rest[..rest.len() - next.len()];
        let last = self.cur.last().and_then(|l| l.last()).and_then(|s| s.text.chars().next_back());
        let ended = gap.contains('\n') && !gap.contains('\u{3000}') && last.is_some_and(unspaced);
        self.owed = ended && next.is_empty();
        ended && next.chars().next().is_none_or(unspaced)
    }

    fn text(&mut self, s: &str, inh: Inh) {
        for (i, ch) in s.char_indices() {
            if ch.is_whitespace() && ch != '\u{a0}' {
                if self.last_ws || !self.has_content {
                    continue;
                }
                if !self.runs_on(&s[i..]) {
                    self.push_char(' ', inh);
                }
                self.last_ws = true;
            } else {
                if inh.upper {
                    for u in ch.to_uppercase() {
                        self.push_char(u, inh);
                    }
                } else {
                    self.push_char(ch, inh);
                }
                self.last_ws = false;
            }
        }
    }

    fn newline(&mut self) {
        if !self.has_content {
            return;
        }
        self.cur.push(Vec::new());
        self.last_ws = true;
        self.owed = false;
    }

    fn flush(&mut self) {
        let mut lines = std::mem::take(&mut self.cur);
        let had = self.has_content;
        self.has_content = false;
        self.last_ws = true;
        self.owed = false;
        if !had {
            return;
        }
        for line in lines.iter_mut() {
            if let Some(last) = line.last_mut() {
                let t = last.text.trim_end().len();
                last.text.truncate(t);
            }
            line.retain(|s| !s.text.is_empty());
        }
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        while lines.first().is_some_and(|l| l.is_empty()) {
            lines.remove(0);
        }
        if lines.is_empty() {
            return;
        }
        let meta = self.meta;
        for line in lines.iter_mut() {
            polish(line);
        }
        let kind = if let Some(level) = self.heading {
            Kind::Heading(level)
        } else if meta.poem || lines.len() > 1 || meta.center {
            Kind::Lines
        } else {
            Kind::Para { indent: !meta.noindent }
        };
        let inset = meta.inset + u8::from(meta.poem && !meta.center);
        if kind == Kind::Lines && meta.poem {
            if let (Some(last), Some(&st)) = (self.blocks.last_mut(), self.stanza_of.last()) {
                if last.kind == Kind::Lines && st == self.stanza && last.inset == inset {
                    last.lines.extend(lines);
                    return;
                }
            }
        }
        self.blocks.push(Block { kind, lines, inset, center: meta.center, fig: None });
        self.stanza_of.push(self.stanza);
    }

    /// A caption that follows its picture instead of sitting inside the
    /// same box still belongs to it.
    fn adopt_caption(&mut self, mark: usize) {
        if mark == 0 || mark >= self.blocks.len() {
            return;
        }
        let owner = &self.blocks[mark - 1];
        if owner.kind != Kind::Figure || !owner.lines.is_empty() {
            return;
        }
        let extra: Vec<Block> = self.blocks.drain(mark..).collect();
        self.stanza_of.truncate(mark);
        for b in extra {
            self.blocks[mark - 1].lines.extend(b.lines);
        }
    }

    fn push_break(&mut self) {
        match self.blocks.last() {
            None => {}
            Some(b) if matches!(b.kind, Kind::Break | Kind::Heading(_)) => {}
            _ => {
                self.blocks.push(Block { kind: Kind::Break, lines: Vec::new(), inset: 0, center: true, fig: None });
                self.stanza_of.push(u32::MAX);
            }
        }
    }

    fn walk(&mut self, el: ElementRef, inh: Inh) {
        for child in el.children() {
            match child.value() {
                Node::Text(t) => self.text(t, inh),
                Node::Element(_) => {
                    if let Some(ce) = ElementRef::wrap(child) {
                        self.element(ce, inh);
                    }
                }
                _ => {}
            }
        }
    }

    fn element(&mut self, el: ElementRef, mut inh: Inh) {
        let e = el.value();
        let name = e.name();
        if matches!(
            name,
            "head" | "script" | "style" | "title" | "nav" | "svg" | "map" | "noscript" | "iframe"
                | "form" | "button" | "audio" | "video" | "object"
                // How to say a Japanese word, printed small beside it. In
                // the line itself it would be the same word twice.
                | "rt" | "rp"
        ) {
            return;
        }
        let id = e.attr("id").unwrap_or("");
        if id == "pg-header" || id == "pg-footer" {
            return;
        }
        let class = e.attr("class").unwrap_or("").to_ascii_lowercase();
        let has = |n: &str| class.split_ascii_whitespace().any(|c| c == n);
        let starts = |p: &str| class.split_ascii_whitespace().any(|c| c.starts_with(p));
        if has("pg-boilerplate")
            || starts("pagenum")
            || has("pageno")
            || starts("tnote")
            || starts("transnote")
            || has("covernote")
        {
            return;
        }
        // The printed book's own page numbers, left in the margin of the text.
        if has("pb") || has("pagebreak") || id.starts_with("Page_") || id.starts_with("page_") {
            let t: String = el.text().collect();
            if t.trim().chars().count() <= 8 {
                return;
            }
        }
        // A box holding a picture and a few words is a figure: the words
        // are its caption.
        if self.fig.is_none() && self.heading.is_none() && matches!(name, "div" | "figure" | "p" | "center" | "table") {
            let s = scan(el);
            if s.imgs >= 1 && s.inline == 0 && s.text <= 500 && s.heads == 0 && !(s.imgs > 1 && own_captions(el, s.imgs)) {
                self.flush();
                let mark = self.blocks.len();
                self.fig = Some(Vec::new());
                let inner = Inh { center: true, ..Inh::default() };
                self.walk(el, inner);
                self.flush();
                let figs = self.fig.take().unwrap_or_default();
                let extra: Vec<Block> = self.blocks.drain(mark..).collect();
                self.stanza_of.truncate(mark);
                let mut caption: Vec<Vec<Span>> = extra.into_iter().flat_map(|b| b.lines).collect();
                let last = figs.len().saturating_sub(1);
                for (i, f) in figs.into_iter().enumerate() {
                    let lines = if i == last { std::mem::take(&mut caption) } else { Vec::new() };
                    self.blocks.push(Block { kind: Kind::Figure, lines, inset: 0, center: true, fig: Some(f) });
                    self.stanza_of.push(u32::MAX);
                }
                return;
            }
        }
        let captionish = is_caption(e);
        if captionish && self.cap_skip {
            return;
        }
        if decoish(&class) {
            inh.deco = true;
        }
        let style = e.attr("style").unwrap_or("").replace(' ', "").to_ascii_lowercase();
        if has("center") || has("centered") || has("c") || has("ctr") || has("tac") || has("ac")
            || has("align-center") || has("nindc") || name == "center"
            || style.contains("text-align:center")
        {
            inh.center = true;
        }
        if has("nind") || has("noindent") || has("no-indent") || has("noind") || has("ni") {
            inh.noindent = true;
        }
        if starts("smcap") || has("sc") || has("smallcaps") || has("allsmcap") {
            inh.upper = true;
        }
        let poemish = starts("poem") || starts("poetry") || has("verse") || starts("stanza");

        match name {
            "br" => self.newline(),
            "hr" => {
                self.flush();
                self.push_break();
            }
            "img" => {
                if let Some(f) = usable_img(e).filter(|_| !inh.deco) {
                    if let Some(figs) = self.fig.as_mut() {
                        figs.push(f);
                    } else if !self.has_content && self.heading.is_none() {
                        self.flush();
                        self.blocks.push(Block { kind: Kind::Figure, lines: Vec::new(), inset: 0, center: true, fig: Some(f) });
                        self.stanza_of.push(u32::MAX);
                    }
                } else if let Some(alt) = e.attr("alt") {
                    // A decorated initial is still the first letter of the sentence.
                    let a = alt.trim();
                    if !a.is_empty() && a.chars().count() <= 2 && a.chars().all(char::is_alphabetic) {
                        self.text(a, inh);
                    }
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush();
                // A picture set into a heading opens the chapter, and its
                // caption is no part of the title.
                let figs: Vec<Fig> = el
                    .descendants()
                    .filter_map(|n| match n.value() {
                        Node::Element(e) if e.name() == "img" => usable_img(e),
                        _ => None,
                    })
                    .collect();
                if !figs.is_empty() && self.fig.is_none() {
                    let mark = self.blocks.len();
                    self.fig = Some(Vec::new());
                    for d in el.descendants().skip(1).filter_map(ElementRef::wrap) {
                        let nested = d
                            .ancestors()
                            .take_while(|a| a.id() != el.id())
                            .filter_map(ElementRef::wrap)
                            .any(|a| is_caption(a.value()));
                        if is_caption(d.value()) && !nested {
                            self.walk(d, Inh { center: true, ..Inh::default() });
                            self.flush();
                        }
                    }
                    self.fig = None;
                    let extra: Vec<Block> = self.blocks.drain(mark..).collect();
                    self.stanza_of.truncate(mark);
                    let mut caption: Vec<Vec<Span>> = extra.into_iter().flat_map(|b| b.lines).collect();
                    let last = figs.len() - 1;
                    for (i, mut f) in figs.into_iter().enumerate() {
                        f.lead = true;
                        let lines = if i == last { std::mem::take(&mut caption) } else { Vec::new() };
                        self.blocks.push(Block { kind: Kind::Figure, lines, inset: 0, center: true, fig: Some(f) });
                        self.stanza_of.push(u32::MAX);
                    }
                    self.cap_skip = true;
                }
                self.heading = Some(name.as_bytes()[1] - b'0');
                inh.upper = false;
                self.walk(el, inh);
                self.flush();
                self.heading = None;
                self.cap_skip = false;
            }
            "p" => {
                let mut acc = (0, 0, 0);
                link_stats(el, false, &mut acc);
                if acc.1 > 0 && acc.0 == acc.1 {
                    return;
                }
                self.flush();
                let mark = self.blocks.len();
                if poemish {
                    inh.poem = true;
                }
                self.walk(el, inh);
                self.flush();
                if inh.poem {
                    self.stanza += 1;
                }
                if captionish && self.fig.is_none() {
                    self.adopt_caption(mark);
                }
            }
            "blockquote" => {
                self.flush();
                inh.inset += 1;
                self.walk(el, inh);
                self.flush();
            }
            "pre" => {
                self.flush();
                let raw: String = el.text().collect();
                self.push_pre(&raw);
            }
            "div" | "section" | "article" | "main" | "header" | "footer" | "body" | "html"
            | "center" | "table" | "tbody" | "thead" | "tfoot" | "tr" | "ul" | "ol" | "dl"
            | "dd" | "dt" | "li" | "address" | "aside" | "figure" | "figcaption" => {
                let listish = matches!(name, "table" | "ul" | "ol")
                    || starts("toc")
                    || starts("contents");
                if listish {
                    let mut acc = (0, 0, 0);
                    link_stats(el, false, &mut acc);
                    if acc.2 >= 3 && acc.0 * 10 >= acc.1 * 6 {
                        return;
                    }
                    let (mut rows, mut linked) = (0, 0);
                    count_rows(el, &mut rows, &mut linked);
                    if rows >= 3 && linked * 10 >= rows * 6 {
                        return;
                    }
                }
                self.flush();
                let mark = self.blocks.len();
                if poemish {
                    inh.poem = true;
                    self.stanza += 1;
                }
                if matches!(name, "tr" | "li" | "dt" | "dd") {
                    inh.noindent = true;
                }
                if name == "li" {
                    self.text("• ", inh);
                }
                self.walk(el, inh);
                self.flush();
                if poemish {
                    self.stanza += 1;
                }
                if captionish && self.fig.is_none() {
                    self.adopt_caption(mark);
                }
            }
            "td" | "th" => {
                self.walk(el, inh);
                self.text(" ", inh);
            }
            "i" | "em" | "cite" | "var" | "dfn" => {
                inh.st.italic = true;
                self.walk(el, inh);
            }
            "b" | "strong" => {
                inh.st.bold = true;
                self.walk(el, inh);
            }
            "sup" => {
                let t: String = el.text().collect();
                let t = t.trim();
                if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) {
                    self.text(&superscript(t), inh);
                } else {
                    self.walk(el, inh);
                }
            }
            _ => self.walk(el, inh),
        }
    }

    fn push_pre(&mut self, raw: &str) {
        let mut lines: Vec<String> = raw
            .lines()
            .map(|l| l.trim_end().replace('\t', "    "))
            .collect();
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        while lines.first().is_some_and(|l| l.is_empty()) {
            lines.remove(0);
        }
        if lines.is_empty() {
            return;
        }
        let common = lines
            .iter()
            .filter(|l| !l.is_empty())
            .map(|l| l.len() - l.trim_start().len())
            .min()
            .unwrap_or(0);
        // Old plain text broke long lines of verse by hand and indented the
        // rest. Put those lines back together; the page will break them again
        // where it needs to.
        let mut joined: Vec<String> = Vec::new();
        let mut last_len = 0usize;
        let mut last_indent = 0usize;
        for l in lines {
            let l = if l.is_empty() { l } else { l[common.min(l.len())..].to_string() };
            let indent = l.len() - l.trim_start().len();
            let len = l.chars().count();
            let continues = !l.is_empty() && indent >= 3 && indent > last_indent && last_len >= 58;
            match joined.last_mut() {
                Some(prev) if continues => {
                    prev.push(' ');
                    prev.push_str(l.trim_start());
                }
                _ => {
                    last_indent = indent;
                    joined.push(l);
                }
            }
            last_len = len;
        }
        let lines = joined
            .into_iter()
            .map(|l| if l.is_empty() { Vec::new() } else { vec![Span { text: l, st: St::default() }] })
            .collect();
        self.blocks.push(Block { kind: Kind::Pre, lines, inset: 0, center: false, fig: None });
        self.stanza_of.push(u32::MAX);
    }
}

/// Small courtesies to old plain-text habits: real dashes, real quotation
/// marks, and _underscored_ words set in italic.
/// True after an abbreviation that reads as one with the number it leads.
fn tied(before: &str) -> bool {
    ["Fig.", "Figs.", "fig.", "figs.", "Pl.", "No.", "Vol.", "Chap.", " p.", "(p.", " pp.", "(pp."]
        .iter()
        .any(|a| before.ends_with(a))
}

fn polish(line: &mut Vec<Span>) {
    let mut prev: Option<char> = None;
    for sp in line.iter_mut() {
        let chars: Vec<char> = sp.text.chars().collect();
        let mut out = String::with_capacity(sp.text.len());
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            let next = chars.get(i + 1).copied();
            let opening = match prev {
                None => true,
                Some(p) => p.is_whitespace() || matches!(p, '(' | '[' | '{' | '—' | '–' | '“' | '‘' | '-'),
            };
            let pushed = match c {
                '-' if next == Some('-') => {
                    while chars.get(i + 1) == Some(&'-') {
                        i += 1;
                    }
                    '—'
                }
                '"' => {
                    if opening && next.is_some_and(|n| !n.is_whitespace()) { '“' } else { '”' }
                }
                '\'' => {
                    if prev.is_some_and(|p| p.is_alphanumeric()) {
                        '’'
                    } else if opening && next.is_some_and(|n| !n.is_whitespace()) {
                        '‘'
                    } else {
                        '’'
                    }
                }
                '`' => '‘',
                // "Fig. 6" stays together at the end of a line.
                ' ' if next.is_some_and(|n| n.is_ascii_digit()) && tied(&out) => '\u{a0}',
                c => c,
            };
            out.push(pushed);
            prev = Some(pushed);
            i += 1;
        }
        sp.text = out;
    }
    // _emphasis_
    let mut out: Vec<Span> = Vec::with_capacity(line.len());
    for sp in line.drain(..) {
        if sp.st.italic || !sp.text.contains('_') {
            out.push(sp);
            continue;
        }
        let mut rest = sp.text.as_str();
        loop {
            let Some(a) = rest.find('_') else { break };
            let before_ok = rest[..a].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
            let after = &rest[a + 1..];
            let Some(b) = after.find('_') else { break };
            let inner = &after[..b];
            let tail = &after[b + 1..];
            let after_ok = tail.chars().next().is_none_or(|c| !c.is_alphanumeric());
            if before_ok && after_ok && !inner.is_empty() && inner.len() < 400
                && !inner.starts_with(' ') && !inner.ends_with(' ')
            {
                if a > 0 {
                    out.push(Span { text: rest[..a].to_string(), st: sp.st });
                }
                out.push(Span { text: inner.to_string(), st: St { italic: true, ..sp.st } });
                rest = tail;
            } else {
                break;
            }
        }
        if !rest.is_empty() {
            out.push(Span { text: rest.to_string(), st: sp.st });
        }
    }
    *line = out;
}

impl Book {
    /// The first words of the book proper, past its title page and
    /// whatever was written about it by others.
    pub fn opening(&self) -> String {
        const FRONT: [&str; 14] = [
            "preface", "introduct", "contents", "illustrations", "note", "transcriber", "foreword", "dedicat",
            "advertisement", "to the reader", "biograph", "copyright", "by the same", "editor",
        ];
        const FIRST: [&str; 13] = [
            "chapter", "letter", "book", "part", "canto", "stave", "volume", "prologue", "prelude", "act ", "i.", "1.",
            "first",
        ];
        let name = |b: &Block| b.text().trim().to_lowercase();
        let heads = |k: &Kind| matches!(k, Kind::Heading(_));
        // Where a stretch under a heading begins to speak.
        let speaks = |from: usize, least: usize| {
            let rest = self.blocks[from..].iter().take_while(|b| !heads(&b.kind)).take(12);
            let mut rest = rest.filter(|b| matches!(b.kind, Kind::Para { .. } | Kind::Lines));
            rest.find(|b| b.text().chars().count() >= least && speech(&b.text()))
        };
        let after = |i: usize, least: usize| speaks(i + 1, least);
        let at = |want: &dyn Fn(&str) -> bool, least: usize| {
            let named = self.blocks.iter().enumerate().filter(|(_, b)| heads(&b.kind));
            named.filter(|(_, b)| want(&name(b))).find_map(|(i, _)| after(i, least))
        };
        let first = |s: &str| s == "i" || s == "1" || FIRST.iter().any(|k| s.starts_with(k));
        let front = |s: &str| FRONT.iter().any(|k| s.contains(k));
        let found = at(&first, 40)
            .or_else(|| at(&|s| !front(s), 120))
            .or_else(|| self.blocks.iter().find(|b| matches!(b.kind, Kind::Para { .. }) && b.text().chars().count() >= 120 && speech(&b.text())));
        let Some(b) = found else { return String::new() };
        short(&b.said())
    }

    pub fn open(path: &std::path::Path) -> Result<Book, String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&bytes);
        let is_html = path.extension().is_some_and(|e| e == "html" || e == "htm");
        Ok(if is_html { Book::from_html(&text) } else { Book::from_text(&text) })
    }

    pub fn from_html(src: &str) -> Book {
        let doc = Html::parse_document(src);
        let mut p = Parser { last_ws: true, ..Parser::default() };
        p.walk(doc.root_element(), Inh::default());
        p.flush();
        drop_contents(&mut p.blocks);
        while p.blocks.last().is_some_and(|b| b.kind == Kind::Break) {
            p.blocks.pop();
        }
        Book { blocks: p.blocks }
    }

    pub fn from_text(src: &str) -> Book {
        let mut body: Vec<&str> = Vec::new();
        let mut started = false;
        let has_markers = src.contains("*** START OF");
        for line in src.lines() {
            let l = line.trim_end();
            if l.starts_with("*** START OF") {
                started = true;
                body.clear();
                continue;
            }
            if l.starts_with("*** END OF") {
                break;
            }
            if started || !has_markers {
                body.push(l);
            }
        }
        let mut blocks: Vec<Block> = Vec::new();
        let mut para: Vec<&str> = Vec::new();
        let mut blanks_before = 0usize;
        let mut blanks = 0usize;
        let finish = |para: &mut Vec<&str>, blanks_before: usize, blocks: &mut Vec<Block>| {
            if para.is_empty() {
                return;
            }
            let joined = para.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ");
            let letters: Vec<char> = joined.chars().filter(|c| c.is_alphabetic()).collect();
            let shouting = !letters.is_empty() && letters.iter().all(|c| c.is_uppercase());
            let lead = joined.to_ascii_uppercase();
            let titled = ["CHAPTER", "BOOK ", "PART ", "VOLUME", "SECTION", "LETTER ", "ACT ", "CANTO"]
                .iter()
                .any(|k| lead.starts_with(k));
            let short = para.len() <= 2 && joined.chars().count() <= 64;
            let one = |text: &str| vec![Span { text: text.to_string(), st: St::default() }];
            let (kind, mut lines) = if short && blanks_before >= 2 && (shouting || titled) {
                (Kind::Heading(2), para.iter().map(|l| one(l.trim())).collect::<Vec<_>>())
            } else if para.len() >= 2
                && (para.iter().all(|l| l.starts_with(' '))
                    || para.iter().map(|l| l.chars().count()).max().unwrap_or(0) < 52)
            {
                (Kind::Lines, para.iter().map(|l| one(l.trim())).collect())
            } else {
                (Kind::Para { indent: true }, vec![one(&joined)])
            };
            for l in lines.iter_mut() {
                polish(l);
            }
            let inset = u8::from(kind == Kind::Lines);
            blocks.push(Block { kind, lines, inset, center: false, fig: None });
            para.clear();
        };
        for l in body {
            if l.trim().is_empty() {
                finish(&mut para, blanks_before, &mut blocks);
                blanks += 1;
            } else {
                if para.is_empty() {
                    blanks_before = blanks;
                }
                blanks = 0;
                para.push(l);
            }
        }
        finish(&mut para, blanks_before, &mut blocks);
        Book { blocks }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_book_begins_where_its_story_does() {
        let html = "<h1>Moby-Dick</h1><h2>Introduction</h2><p>This celebrated work was first published in London, and has \
            been admired by a great many learned persons ever since that day, as the editor will show.</p>\
            <h2>CHAPTER 1. Loomings.</h2><p>Call me Ishmael. Some years ago, never mind how long precisely.</p>";
        assert_eq!(Book::from_html(html).opening(), "Call me Ishmael. Some years ago, never mind how long precisely.");
    }

    #[test]
    fn sentences_are_told_apart() {
        let text = "Mr. Pepys went up. “Is it so?” said he. “It is!” Then to bed at 10.30, with J. Evelyn";
        let all: Vec<&str> = sentences(text).into_iter().map(|r| &text[r]).collect();
        assert_eq!(all, ["Mr. Pepys went up.", "“Is it so?” said he.", "“It is!”", "Then to bed at 10.30, with J. Evelyn"]);
        assert!(sentences("").is_empty());
    }

    /// Every line of a book, one after another.
    fn told(html: &str) -> String {
        Book::from_html(html).blocks.iter().map(block_text).collect::<Vec<_>>().join("|")
    }

    #[test]
    fn a_list_of_chapters_goes_and_what_is_written_under_it_stays() {
        let list = "<h2>INDHOLD</h2><p>Marie<br>Vise<br>Huset ved Havet<br>Mor<br>Den store By</p><h2>MARIE</h2><p>Det var.</p>";
        assert!(!told(list).contains("Huset"));
        let poem = "<h2>INDHOLD</h2><p>Solen har svigtet mig,<br>Lyset er stængt,<br>Polarnattens Mørke<br>paa Jorden sænkt.</p><h2>MARIE</h2><p>Det var.</p>";
        assert!(told(poem).contains("Polarnattens"));
    }

    #[test]
    fn the_end_of_a_line_is_no_space_in_japanese() {
        assert_eq!(told("<p>門の下で\n<ruby>待<rt>ま</rt></ruby>つて\nゐた。</p>"), "門の下で待つてゐた。");
        assert_eq!(told("<p>門の下で\n<i>Rashomon</i>\nを待つ</p>"), "門の下で Rashomon を待つ");
        assert_eq!(told("<p>the gate\n<i>at</i>\nKyoto</p>"), "the gate at Kyoto");
        assert_eq!(told("<p>門\n</p><p>Kyoto</p>"), "門|Kyoto");
    }

    #[test]
    fn a_poem_keeps_its_lines() {
        let html = "<h2>Canto I</h2><p>In the midway of this our mortal life,<br>I found me in a gloomy wood, astray</p>";
        assert_eq!(Book::from_html(html).opening().lines().count(), 2);
    }

    #[test]
    fn a_file_says_what_it_is() {
        let html = "<head><meta name=\"dc.title\" content=\"Scott&#39;s Last\n Expedition\">\
            <meta name=\"dc.creator\" content=\"Scott, Robert Falcon, 1868-1912\"></head>";
        let (title, author) = card(html).unwrap();
        assert_eq!((title.as_str(), author.as_str()), ("Scott's Last Expedition", "Scott, Robert Falcon, 1868-1912"));
        assert_eq!(card("<p>nothing</p>"), None);
    }

    #[test]
    fn the_same_words_are_known_in_another_setting() {
        assert_eq!(bare("“Up, and to the Office—”"), bare("Up and to the office"));
    }
}
