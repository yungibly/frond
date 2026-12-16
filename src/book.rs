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

pub struct Book {
    pub blocks: Vec<Block>,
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
    /// Set while inside a figure: the pictures found so far.
    fig: Option<Vec<Fig>>,
    /// Set while reading a heading whose caption went to its picture.
    cap_skip: bool,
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

fn block_text(b: &Block) -> String {
    b.lines
        .iter()
        .flat_map(|l| l.iter())
        .map(|s| s.text.as_str())
        .collect()
}

/// A book's own table of contents points at pages that no longer exist.
/// Leaf keeps its own, so the printed one is set aside.
fn drop_contents(blocks: &mut Vec<Block>) {
    let mut i = 0;
    while i < blocks.len() {
        if let Kind::Heading(level) = blocks[i].kind {
            let name: String = block_text(&blocks[i])
                .to_lowercase()
                .chars()
                .filter(|c| c.is_alphabetic() || *c == ' ')
                .collect();
            if matches!(
                name.trim(),
                "contents" | "table of contents" | "the contents" | "list of illustrations" | "illustrations"
            ) {
                let mut j = i + 1;
                let mut prose = false;
                while j < blocks.len() {
                    match blocks[j].kind {
                        Kind::Heading(l) if l <= level => break,
                        Kind::Para { .. } if block_text(&blocks[j]).len() >= 300 => prose = true,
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
        match line.last_mut() {
            Some(sp) if sp.st == st => sp.text.push(ch),
            _ => line.push(Span { text: ch.to_string(), st }),
        }
    }

    fn text(&mut self, s: &str, inh: Inh) {
        for ch in s.chars() {
            if ch.is_whitespace() && ch != '\u{a0}' {
                if self.last_ws || !self.has_content {
                    continue;
                }
                self.push_char(' ', inh);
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
    }

    fn flush(&mut self) {
        let mut lines = std::mem::take(&mut self.cur);
        let had = self.has_content;
        self.has_content = false;
        self.last_ws = true;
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
