use crate::book::{Block, Book, Fig, Kind, Span, St, unspaced};
use std::collections::VecDeque;
use crate::paint::width;
use textwrap::core::Fragment;
use textwrap::wrap_algorithms::{Penalties, wrap_optimal_fit};
use unicode_width::UnicodeWidthChar;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Body,
    Title,
    Chapter,
    Section,
    Mono,
    Ornament,
    /// A row kept clear for a picture.
    Figure,
    Caption,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub segs: Vec<(String, St)>,
    pub x: usize,
    pub role: Role,
    pub block: u32,
    pub idx: u32,
}

/// A picture's place on a page, in character cells within the text column.
#[derive(Clone, Debug)]
pub struct Placed {
    pub src: String,
    pub x: usize,
    pub y: usize,
    pub cols: usize,
    pub rows: usize,
}

pub struct Page {
    pub lines: Vec<Option<Line>>,
    /// A page that opens a chapter carries no running head.
    pub opener: bool,
    pub images: Vec<Placed>,
}

impl Page {
    /// Where the page begins in the book. Pictures drift from where they
    /// were mentioned, so the text is what counts.
    pub fn first(&self) -> (u32, u32) {
        self.text_first()
            .or_else(|| self.lines.iter().flatten().next().map(|l| (l.block, l.idx)))
            .unwrap_or((u32::MAX, 0))
    }

    fn text_first(&self) -> Option<(u32, u32)> {
        self.lines
            .iter()
            .flatten()
            .find(|l| !matches!(l.role, Role::Figure | Role::Caption))
            .map(|l| (l.block, l.idx))
    }
}

/// Asks how many columns and rows a picture should take, given the most it
/// may have. None when the picture cannot be shown.
pub type Fit<'a> = &'a dyn Fn(&Fig, usize, usize) -> Option<(usize, usize)>;

pub struct TocEntry {
    pub title: String,
    pub level: u8,
    pub page: usize,
}

pub struct Laid {
    pub pages: Vec<Page>,
    pub toc: Vec<TocEntry>,
}

impl Laid {
    /// The page a place in the book falls on. Pictures drift from where
    /// they were mentioned, so pages are not strictly in the book's order:
    /// an exact match first, then the picture itself, then the text.
    pub fn page_of(&self, anchor: (u32, u32)) -> usize {
        if let Some(i) = self.pages.iter().position(|p| p.first() == anchor) {
            return i;
        }
        let pictured = |p: &Page| {
            p.lines.iter().flatten().any(|l| l.block == anchor.0 && matches!(l.role, Role::Figure | Role::Caption))
        };
        if let Some(i) = self.pages.iter().position(pictured) {
            return i;
        }
        self.pages
            .iter()
            .rposition(|p| p.text_first().is_some_and(|f| f <= anchor))
            .unwrap_or(0)
    }
}

#[derive(Debug, Clone, Default)]
struct Frag {
    pieces: Vec<(String, St)>,
    w: usize,
    sp: usize,
}

impl Fragment for Frag {
    fn width(&self) -> f64 {
        self.w as f64
    }
    fn whitespace_width(&self) -> f64 {
        self.sp as f64
    }
    fn penalty_width(&self) -> f64 {
        0.0
    }
}

fn push_seg(segs: &mut Vec<(String, St)>, t: &str, st: St) {
    match segs.last_mut() {
        Some((s, last)) if *last == st => s.push_str(t),
        _ => segs.push((t.to_string(), st)),
    }
}

/// Chinese and Japanese may break between any two characters, but no line
/// of them begins with a stop or a closing mark, or ends with an opening
/// one.
fn parts(before: char, after: char) -> bool {
    const NEVER_LAST: &str = "（［｛〔〈《「『【〖〘〝“‘([{";
    const NEVER_FIRST: &str = "、。，．・：；？！﹔﹐﹑﹖﹗）］｝〕〉》」』】〗〙〟”’)]}…‥—～ー々〻ゝゞヽヾぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ,.:;?!";
    (unspaced(before) || unspaced(after)) && !NEVER_LAST.contains(before) && !NEVER_FIRST.contains(after)
}

/// Words, with the places a line may break: at spaces, after a dash, after
/// the hyphen of a compound.
fn fragments(spans: &[Span], max: usize) -> Vec<Frag> {
    let mut out: Vec<Frag> = Vec::new();
    let mut cur = Frag::default();
    let mut may_break = false;
    let mut before: Option<char> = None;
    for sp in spans {
        for ch in sp.text.chars() {
            if ch == ' ' {
                if !cur.pieces.is_empty() {
                    cur.sp = 1;
                    out.push(std::mem::take(&mut cur));
                } else if let Some(last) = out.last_mut() {
                    last.sp = 1;
                }
                may_break = false;
                before = None;
                continue;
            }
            let shown = if ch == '\u{a0}' { ' ' } else { ch };
            let cw = shown.width().unwrap_or(0);
            let apart = before.is_some_and(|b| parts(b, ch));
            if apart || (may_break && ch.is_alphanumeric() && cur.w >= 2) || (cur.w + cw > max && cur.w > 0) {
                out.push(std::mem::take(&mut cur));
            }
            before = Some(ch);
            may_break = matches!(ch, '—' | '-' | '–' | '/');
            let mut b = [0u8; 4];
            push_seg(&mut cur.pieces, shown.encode_utf8(&mut b), sp.st);
            cur.w += cw;
        }
    }
    if !cur.pieces.is_empty() {
        out.push(cur);
    }
    out
}

fn join(frs: &[Frag]) -> Vec<(String, St)> {
    let mut segs: Vec<(String, St)> = Vec::new();
    for (i, f) in frs.iter().enumerate() {
        for (t, st) in &f.pieces {
            push_seg(&mut segs, t, *st);
        }
        if i + 1 < frs.len() && f.sp > 0 {
            let st = match (f.pieces.last(), frs[i + 1].pieces.first()) {
                (Some(a), Some(b)) if a.1 == b.1 => a.1,
                _ => St::default(),
            };
            push_seg(&mut segs, " ", st);
        }
    }
    segs
}

fn wrap(frags: &[Frag], first: usize, rest: usize) -> Vec<Vec<(String, St)>> {
    if frags.is_empty() {
        return Vec::new();
    }
    let widths = [first.max(1) as f64, rest.max(1) as f64];
    match wrap_optimal_fit(frags, &widths, &Penalties::new()) {
        Ok(lines) => lines.into_iter().map(join).collect(),
        Err(_) => {
            let mut lines = Vec::new();
            let mut start = 0;
            let mut w = 0;
            let mut limit = first;
            for (i, f) in frags.iter().enumerate() {
                if w + f.w > limit && i > start {
                    lines.push(join(&frags[start..i]));
                    start = i;
                    w = 0;
                    limit = rest;
                }
                w += f.w + f.sp;
            }
            lines.push(join(&frags[start..]));
            lines
        }
    }
}

fn seg_width(segs: &[(String, St)]) -> usize {
    segs.iter().map(|(t, _)| width(t)).sum()
}

fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect::<String>().trim().to_string()
}

fn wrap_plain(s: &str, max: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in s.split(' ').filter(|w| !w.is_empty()) {
        if !cur.is_empty() && width(&cur) + 1 + width(word) > max {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

fn letterspace(s: &str) -> String {
    let mut out = String::new();
    for (i, word) in s.split(' ').filter(|w| !w.is_empty()).enumerate() {
        if i > 0 {
            out.push_str("   ");
        }
        for (j, ch) in word.chars().enumerate() {
            if j > 0 {
                out.push(' ');
            }
            out.push(ch);
        }
    }
    out
}

struct Comp {
    lines: Vec<Line>,
    before: usize,
    after: usize,
    break_before: bool,
    keep_next: bool,
    split: bool,
    sink: usize,
    head: Option<(String, u8)>,
    figure: Option<(String, usize, usize)>,
}

fn compose(b: &Block, bi: u32, prev: Option<&Block>, measure: usize, text_h: usize, loose: bool, fit: Fit) -> Comp {
    let mut lines: Vec<Line> = Vec::new();
    let mut c = Comp {
        lines: Vec::new(),
        before: 1,
        after: 1,
        break_before: false,
        keep_next: false,
        split: true,
        sink: 0,
        head: None,
        figure: None,
    };
    let inset = (b.inset as usize * 4).min(measure / 4);
    let m = measure.saturating_sub(inset * 2).max(10);
    match b.kind {
        Kind::Heading(level) => {
            let texts: Vec<String> = b.lines.iter().map(|l| plain(l)).filter(|s| !s.is_empty()).collect();
            let role = match level {
                1 => Role::Title,
                2 => Role::Chapter,
                _ => Role::Section,
            };
            for t in &texts {
                let shown = if level == 1 {
                    let up = t.to_uppercase();
                    let spaced = letterspace(&up);
                    if width(&spaced) <= measure { vec![spaced] } else { wrap_plain(&up, measure.min(48)) }
                } else {
                    wrap_plain(t, measure.min(52))
                };
                for piece in shown {
                    let x = measure.saturating_sub(width(&piece)) / 2;
                    lines.push(Line { segs: vec![(piece, St::default())], x, role, block: bi, idx: lines.len() as u32 });
                }
            }
            let major = level <= 2;
            c.before = if major { 3 } else { 2 };
            c.after = if major { 2 } else { 1 };
            c.break_before = major;
            c.keep_next = true;
            c.split = false;
            c.sink = if major { (text_h / 6).min(5) } else { 0 };
            if !texts.is_empty() {
                c.head = Some((texts.join(" · "), level));
            }
        }
        Kind::Para { indent } => {
            let after_para = prev.is_some_and(|p| matches!(p.kind, Kind::Para { .. }) && p.inset == b.inset);
            // Paragraphs are told apart by an indent, as in a book, or by a
            // clear line between them, never both.
            let ind = if indent && after_para && !loose { 3 } else { 0 };
            let spans = b.lines.first().map(|l| l.as_slice()).unwrap_or(&[]);
            let frags = fragments(spans, m.saturating_sub(ind).max(4));
            for (i, segs) in wrap(&frags, m - ind.min(m - 1), m).into_iter().enumerate() {
                let x = inset + if i == 0 { ind } else { 0 };
                lines.push(Line { segs, x, role: Role::Body, block: bi, idx: i as u32 });
            }
            c.before = usize::from(loose || !after_para);
            c.after = 0;
        }
        Kind::Lines => {
            for src in &b.lines {
                if src.is_empty() {
                    lines.push(Line { segs: Vec::new(), x: 0, role: Role::Body, block: bi, idx: lines.len() as u32 });
                    continue;
                }
                let frags = fragments(src, m);
                for (i, segs) in wrap(&frags, m, m.saturating_sub(3).max(4)).into_iter().enumerate() {
                    let x = if b.center {
                        measure.saturating_sub(seg_width(&segs)) / 2
                    } else {
                        inset + if i == 0 { 0 } else { 3 }
                    };
                    lines.push(Line { segs, x, role: Role::Body, block: bi, idx: lines.len() as u32 });
                }
            }
            c.split = lines.len() > 6;
        }
        Kind::Pre => {
            let widest = b.lines.iter().map(|l| l.first().map_or(0, |s| width(&s.text))).max().unwrap_or(0);
            let x = if widest < measure { ((measure - widest) / 2).min(4) } else { 0 };
            let avail = measure - x;
            for src in &b.lines {
                let text = src.first().map(|s| s.text.as_str()).unwrap_or("");
                if width(text) <= avail {
                    let segs = if text.is_empty() { Vec::new() } else { vec![(text.to_string(), St::default())] };
                    lines.push(Line { segs, x, role: Role::Mono, block: bi, idx: lines.len() as u32 });
                    continue;
                }
                // Too long for the page: turn it over onto a hanging line,
                // the way long lines of verse have always been set.
                let indent = (text.len() - text.trim_start().len()).min(avail / 3);
                let span = [Span { text: text.trim_start().to_string(), st: St::default() }];
                let first = avail - indent;
                let rest = first.saturating_sub(4).max(8);
                let frags = fragments(&span, rest);
                for (i, segs) in wrap(&frags, first, rest).into_iter().enumerate() {
                    let lx = x + indent + if i == 0 { 0 } else { 4 };
                    lines.push(Line { segs, x: lx, role: Role::Mono, block: bi, idx: lines.len() as u32 });
                }
            }
            c.split = lines.len() > 6;
        }
        Kind::Break => {
            let orn = "*   *   *";
            lines.push(Line {
                segs: vec![(orn.to_string(), St::default())],
                x: measure.saturating_sub(width(orn)) / 2,
                role: Role::Ornament,
                block: bi,
                idx: 0,
            });
            c.split = false;
        }
        Kind::Figure => {
            let cap_w = measure.min(54);
            let mut cap: Vec<Line> = Vec::new();
            for src in &b.lines {
                if src.is_empty() {
                    continue;
                }
                let frags = fragments(src, cap_w);
                for segs in wrap(&frags, cap_w, cap_w) {
                    let x = measure.saturating_sub(seg_width(&segs)) / 2;
                    cap.push(Line { segs, x, role: Role::Caption, block: bi, idx: 0 });
                }
            }
            let cap_rows = if cap.is_empty() { 0 } else { cap.len() + 1 };
            let mut room = text_h.saturating_sub(cap_rows);
            // A picture that opens a chapter leaves room for the chapter to begin.
            if b.fig.as_ref().is_some_and(|f| f.lead) {
                room = room.saturating_sub(9).max(room / 2);
            }
            let size = b.fig.as_ref().filter(|_| room >= 4).and_then(|f| fit(f, measure, room));
            if let (Some((cols, rows)), Some(f)) = (size, b.fig.as_ref()) {
                let blank = Line { segs: Vec::new(), x: 0, role: Role::Figure, block: bi, idx: 0 };
                lines.resize(rows + usize::from(!cap.is_empty()), blank);
                c.figure = Some((f.src.clone(), cols, rows));
            }
            lines.extend(cap);
            for (i, l) in lines.iter_mut().enumerate() {
                l.idx = i as u32;
            }
            c.split = false;
        }
    }
    c.lines = lines;
    c
}

struct Pager {
    pages: Vec<Page>,
    cur: Vec<Option<Line>>,
    images: Vec<Placed>,
    /// Pictures that did not fit where they were mentioned. They go to the
    /// top of the next page and the text carries on, as in a printed book.
    floats: VecDeque<Comp>,
    opener: bool,
    body: bool,
    /// The page was just opened by a chapter's own picture.
    led: bool,
    pending: usize,
    text_h: usize,
    measure: usize,
}

impl Pager {
    fn fits(&self, n: usize) -> bool {
        self.cur.is_empty() || self.cur.len() + self.pending.max(1) + n <= self.text_h
    }

    fn put_figure(&mut self, c: &Comp) {
        if !self.cur.is_empty() {
            for _ in 0..self.pending.max(1) {
                self.cur.push(None);
            }
        }
        if let Some((src, cols, rows)) = &c.figure {
            self.images.push(Placed {
                src: src.clone(),
                x: self.measure.saturating_sub(*cols) / 2,
                y: self.cur.len(),
                cols: *cols,
                rows: *rows,
            });
        }
        self.cur.extend(c.lines.iter().cloned().map(Some));
        self.pending = 1;
        self.body = true;
    }

    fn turn(&mut self) {
        while matches!(self.cur.last(), Some(None)) {
            self.cur.pop();
        }
        if self.cur.iter().any(|l| l.is_some()) {
            self.pages.push(Page {
                lines: std::mem::take(&mut self.cur),
                opener: self.opener,
                images: std::mem::take(&mut self.images),
            });
        } else {
            self.cur.clear();
            self.images.clear();
        }
        self.opener = false;
        self.body = false;
        self.pending = 0;
        while self.floats.front().is_some_and(|f| self.fits(f.lines.len())) {
            if let Some(f) = self.floats.pop_front() {
                self.put_figure(&f);
            }
        }
    }
}

/// Turns a book into pages of one shape. The same shape always gives the
/// same pages.
/// `fresh` is a line that must begin a page, when there is one: its block,
/// and which of the block's lines it is.
pub fn lay_out(book: &Book, measure: usize, text_h: usize, loose: bool, fit: Fit, fresh: Option<(u32, u32)>) -> Laid {
    let text_h = text_h.max(3);
    let mut toc: Vec<TocEntry> = Vec::new();
    let mut p = Pager {
        pages: Vec::new(),
        cur: Vec::new(),
        images: Vec::new(),
        floats: VecDeque::new(),
        opener: false,
        body: false,
        led: false,
        pending: 0,
        text_h,
        measure,
    };

    let mut prev: Option<&Block> = None;
    for (bi, b) in book.blocks.iter().enumerate() {
        let c = compose(b, bi as u32, prev, measure, text_h, loose, fit);
        // The text reads on as though the picture were not in the way.
        if b.kind != Kind::Figure {
            prev = Some(b);
        }
        let n = c.lines.len();
        if n == 0 {
            continue;
        }
        if b.kind == Kind::Figure {
            let heads_chapter = b.fig.as_ref().is_some_and(|f| f.lead)
                && book.blocks[bi + 1..]
                    .iter()
                    .find(|nb| nb.kind != Kind::Figure)
                    .is_some_and(|nb| matches!(nb.kind, Kind::Heading(l) if l <= 2));
            if heads_chapter && !p.led {
                while !p.cur.is_empty() || !p.floats.is_empty() {
                    p.turn();
                }
                p.put_figure(&c);
                p.opener = true;
                p.led = true;
                continue;
            }
            if p.floats.is_empty() && p.fits(n) {
                p.put_figure(&c);
            } else {
                p.floats.push_back(c);
            }
            continue;
        }
        // A chapter that begins in prose gets a page of its own, even when
        // all that came before it was a title page.
        let opens_prose = c.break_before && !p.cur.is_empty() && !p.body && {
            let level = match b.kind {
                Kind::Heading(l) => l,
                _ => 0,
            };
            let mut found = false;
            for nb in &book.blocks[bi + 1..] {
                match nb.kind {
                    Kind::Heading(l) if l > level => continue,
                    Kind::Figure => continue,
                    Kind::Para { .. } => {
                        found = nb.lines.iter().flatten().map(|s| s.text.len()).sum::<usize>() >= 200;
                        break;
                    }
                    _ => break,
                }
            }
            found
        };
        let led = std::mem::take(&mut p.led);
        if c.break_before && (p.body || opens_prose) && !led {
            p.turn();
            // Pictures still waiting get pages of their own before the chapter starts.
            while !p.cur.is_empty() {
                p.turn();
            }
        }
        let fresh = fresh.filter(|f| f.0 == bi as u32).map(|f| f.1 as usize);
        if fresh == Some(0) {
            while !p.cur.is_empty() {
                p.turn();
            }
        }
        let need = if c.keep_next { n + c.after + 2 } else if !c.split { n } else { n.min(2) };
        let mut gap;
        loop {
            gap = if p.cur.is_empty() { c.sink } else { p.pending.max(c.before) };
            if p.cur.is_empty() || p.cur.len() + gap + need.min(text_h) <= text_h {
                break;
            }
            p.turn();
        }
        if p.cur.is_empty() && c.sink > 0 {
            p.opener = true;
        }
        gap = gap.min(text_h.saturating_sub(p.cur.len() + need.min(text_h)));
        for _ in 0..gap {
            p.cur.push(None);
        }
        if let Some((title, level)) = &c.head {
            if *level <= 3 && toc.last().is_none_or(|t: &TocEntry| t.title != *title || t.page != p.pages.len()) {
                toc.push(TocEntry { title: title.clone(), level: *level, page: p.pages.len() });
            }
        }
        let mut placed = 0;
        while placed < n {
            let room = text_h.saturating_sub(p.cur.len());
            let stop = fresh.filter(|&f| f > placed && f < n).unwrap_or(n);
            let rest = stop - placed;
            if rest <= room {
                p.cur.extend(c.lines[placed..stop].iter().cloned().map(Some));
                placed = stop;
                if stop < n {
                    p.turn();
                    if !p.cur.is_empty() {
                        p.cur.push(None);
                    }
                }
            } else {
                let mut k = room;
                if c.split && rest - k == 1 && k > 2 {
                    k -= 1;
                }
                if !p.cur.is_empty() && k < 2 {
                    k = 0;
                }
                p.cur.extend(c.lines[placed..placed + k].iter().cloned().map(Some));
                placed += k;
                p.turn();
                if !p.cur.is_empty() {
                    // A picture took the top of the new page.
                    p.cur.push(None);
                    p.pending = 0;
                }
            }
        }
        p.pending = c.after;
        if c.head.is_none() {
            p.body = true;
        }
    }
    p.turn();
    while !p.cur.is_empty() || !p.floats.is_empty() {
        p.turn();
    }
    if p.pages.is_empty() {
        p.pages.push(Page { lines: Vec::new(), opener: true, images: Vec::new() });
    }
    Laid { pages: p.pages, toc }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(html: &str, measure: usize) -> Vec<String> {
        let laid = lay_out(&Book::from_html(html), measure, 40, false, &|_, _, _| None, None);
        let shown = |l: &Line| l.segs.iter().map(|s| s.0.as_str()).collect::<String>().trim().to_string();
        laid.pages.iter().flat_map(|p| p.lines.iter().flatten().map(shown)).filter(|l| !l.is_empty()).collect()
    }

    #[test]
    fn chinese_breaks_between_characters_but_not_before_a_stop() {
        let text = "天下大勢分久必合。合久必分「周末七國」分爭并入於秦。".repeat(4);
        let got = lines(&format!("<p>{text}</p>"), 20);
        assert_eq!(got.concat(), text);
        assert!(got.len() >= 10);
        for l in &got {
            assert!(width(l) <= 20, "{l}");
            assert!(!l.starts_with(['。', '」']) && !l.ends_with('「'), "{l}");
        }
        // All but the last are as good as full.
        assert!(got[1..got.len() - 1].iter().all(|l| width(l) >= 14), "{got:?}");
    }

    #[test]
    fn a_line_end_is_a_space_only_where_words_have_them() {
        assert_eq!(lines("<p>雨が\n降る。</p><p>Rain\nfalls.</p>", 40), ["雨が降る。", "Rain falls."]);
    }

    #[test]
    fn a_word_is_not_said_twice() {
        let got = lines("<p><ruby>門<rp>(</rp><rt>もん</rt><rp>)</rp></ruby>の下</p>", 40);
        assert_eq!(got, ["門の下"]);
    }

    #[test]
    fn a_printed_contents_goes_in_any_language() {
        let html = "<h2>SISÄLLYS.</h2><p>Tulukset.</p><p>Paha poika.</p><h2>Tulukset</h2><p>Sotamies tuli marssien maantietä.</p>";
        assert_eq!(lines(html, 60).len(), 2);
    }
}
