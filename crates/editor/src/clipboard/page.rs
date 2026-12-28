// SPDX-License-Identifier: AGPL-3.0-or-later

//! A page read into blocks. Elements are kept on a stack and closed as a
//! browser closes them, so that nothing here calls itself: a page can nest
//! as deep as it likes.

use std::collections::HashMap;
use std::rc::Rc;

use super::blocks::{Block, Cell, Item, List, Loose, Row, gathered};
use super::css::{Rules, Sheet, White, align};
use super::hints::{address, language, note, numbered, ticked};
use super::html::{Tag, Token, Tokens, decoded};
use super::table::{Merged, Table};
use super::words::{self, BOLD, CODE, ITALIC, STRIKE, Say, Span, Style, UNDERLINE, VERBATIM};

/// Elements deeper than this are left out, their words kept.
const DEPTH: usize = 256;
/// Quotes, lists and tables in each other, each one a mark more on a line.
const FRAMES: usize = 40;
/// Empty cells written in a page for the merged ones.
const SPARE: usize = 100_000;

/// The blocks of a page, none of them loose.
pub(super) fn read(html: &str) -> Vec<Block> {
    let mut page = Page {
        // the piece that was copied can come with the page around it
        muted: html.contains("<!--StartFragment-->"),
        ours: html.contains("data-pm-slice"),
        frames: vec![Frame::Blocks(Holder::Page, Vec::new())],
        spare: SPARE,
        ..Page::default()
    };
    for token in Tokens::new(html) {
        match token {
            Token::Open(tag) => page.open(&tag),
            Token::Close(name) => page.close(&name),
            Token::Words(text) => page.say(&decoded(text, false)),
            Token::Css(css) => page.sheet.read(css),
            Token::Comment(text) => page.comment(text.trim()),
        }
    }
    page.shut(0);
    page.flush();
    match page.frames.pop() {
        Some(Frame::Blocks(_, blocks)) => gathered(blocks),
        _ => Vec::new(),
    }
}

/// How what is read now looks.
#[derive(Clone, Default)]
#[expect(clippy::struct_excessive_bools, reason = "each is on or off by itself")]
struct Look {
    style: Style,
    white: Option<White>,
    mono: bool,
    hidden: bool,
    /// 1 to 6 in a heading.
    heading: u8,
    /// In the cell of a header, bold by itself as a heading is.
    head: bool,
    /// In the first line of a folded section.
    summary: bool,
    /// How deep in a list of Word's.
    level: u8,
    /// In the bullet or number of one.
    marker: bool,
    /// Markdown already, a formula of a note.
    written: bool,
    language: Option<Rc<str>>,
}

/// An element that is open.
struct Element {
    name: String,
    /// The look around it.
    before: Look,
    /// How many frames were open around it.
    frames: usize,
    block: bool,
    /// It holds the code being read.
    code: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Holder {
    Page,
    Quote,
}

/// A block that is open.
enum Frame {
    Blocks(Holder, Vec<Block>),
    Fold(Vec<Span>, Vec<Block>),
    List(List),
    /// With how deep it says it is, 0 when it says nothing.
    Item(Item, u8),
    Table(Table),
    Row(Row, Vec<Merged>),
    Cell(Cell, Merged),
}

#[derive(Default)]
struct Page {
    sheet: Sheet,
    elements: Vec<Element>,
    /// How many of each are open.
    counts: HashMap<String, usize>,
    /// Elements left out for being too deep.
    over: usize,
    look: Look,
    frames: Vec<Frame>,
    line: Vec<Span>,
    /// The checkbox before the line.
    task: Option<bool>,
    /// The bullet or number Word wrote before the line.
    marker: String,
    /// Between Word's comments around it.
    marking: bool,
    /// The code being read, and its language.
    code: Option<(String, Option<Rc<str>>)>,
    muted: bool,
    /// Copied from a note.
    ours: bool,
    spare: usize,
}

const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

const BLOCKS: [&str; 51] = [
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "caption",
    "center",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hgroup",
    "hr",
    "html",
    "legend",
    "li",
    "main",
    "menu",
    "nav",
    "ol",
    "optgroup",
    "option",
    "p",
    "pre",
    "search",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

/// What a page does not show as words.
const HIDDEN: [&str; 11] = [
    "annotation",
    "audio",
    "canvas",
    "datalist",
    "head",
    "map",
    "object",
    "select",
    "svg",
    "video",
    "xml",
];

impl Page {
    fn quiet(&self) -> bool {
        self.muted || self.look.hidden
    }

    fn comment(&mut self, text: &str) {
        match text {
            "StartFragment" => self.muted = false,
            "EndFragment" => self.muted = true,
            _ if text.starts_with("[endif]") => self.marking = false,
            _ if text.starts_with("[if") && text.contains("!supportLists") => self.marking = true,
            _ => {}
        }
    }

    fn say(&mut self, text: &str) {
        if self.quiet() {
            return;
        }
        // Word parts a number from its title with a row of these
        let numbered = self.marking || self.look.marker;
        let spaced = numbered.then(|| text.replace('\u{a0}', " "));
        let text = spaced.as_deref().unwrap_or(text);
        if let Some((code, _)) = &mut self.code {
            code.extend(text.chars().filter_map(|sign| match sign {
                '\u{a0}' => Some(' '),
                sign if sign.is_control() && sign != '\n' && sign != '\t' => None,
                sign => Some(sign),
            }));
            return;
        }
        if self.look.level > 0 && numbered {
            self.marker.push_str(text);
            return;
        }
        if self.look.written {
            return self.write(text.trim().to_owned());
        }
        let white = self.look.white.unwrap_or(White::Fold);
        let mut style = self.look.style.clone();
        if white == White::Keep && self.look.mono {
            style.marks |= VERBATIM;
        }
        let mut words = String::with_capacity(text.len());
        for sign in text.chars() {
            match sign {
                '\n' if white != White::Fold => {
                    self.push(std::mem::take(&mut words), &style);
                    self.line.push(broken());
                }
                ' ' | '\t' if white == White::Keep => words.push(sign),
                ' ' | '\t' | '\n' | '\r' | '\u{c}' => {
                    let spaced = match (words.chars().next_back(), self.line.last()) {
                        (Some(last), _) => last == ' ',
                        (None, Some(span)) => {
                            span.say == Say::Break
                                || span.text().is_some_and(|text| text.ends_with(' '))
                        }
                        (None, None) => true,
                    };
                    if !(spaced || sign == '\r' && white == White::Keep) {
                        words.push(' ');
                    }
                }
                '\u{feff}' => {}
                sign if sign.is_control() => {}
                sign => words.push(sign),
            }
        }
        self.push(words, &style);
    }

    /// Adds what is Markdown already.
    fn write(&mut self, markdown: String) {
        self.line.push(Span {
            say: Say::Written(markdown),
            style: self.look.style.clone(),
        });
    }

    fn push(&mut self, words: String, style: &Style) {
        if words.is_empty() {
            return;
        }
        if let Some(Span {
            say: Say::Words(text),
            style: last,
        }) = self.line.last_mut()
            && last == style
        {
            text.push_str(&words);
            return;
        }
        self.line.push(Span {
            say: Say::Words(words),
            style: style.clone(),
        });
    }

    fn open(&mut self, tag: &Tag) {
        let name = tag.name.as_str();
        if VOID.contains(&name) {
            return self.lone(tag);
        }
        if self.elements.len() >= DEPTH {
            self.over += usize::from(!tag.closed);
            return;
        }
        let known = BLOCKS.contains(&name);
        if !self.look.hidden && self.code.is_none() {
            self.make_room(name, known);
        }
        let mut rules = self.rules(tag);
        if !self.quiet()
            && let Some(link) = note(tag)
        {
            self.write(link);
            rules.hidden = Some(true);
        }
        let block = known || rules.block == Some(true);
        if tag.closed && (self.look.hidden || name.contains(':')) {
            return;
        }
        let in_code = self.code.is_some();
        if block && !self.look.hidden && rules.hidden != Some(true) {
            if in_code {
                self.end_line();
            } else {
                self.flush();
            }
        }
        let before = self.look.clone();
        self.restyle(tag, &rules);
        let mut element = Element {
            name: tag.name.clone(),
            before,
            frames: self.frames.len(),
            block,
            code: false,
        };
        if in_code {
            if let Some((_, language @ None)) = &mut self.code {
                language.clone_from(&self.look.language);
            }
        } else if !self.look.hidden {
            let typed = block && self.look.mono && self.look.white == Some(White::Keep);
            if name == "pre" || typed && !matches!(name, "td" | "th" | "tr" | "table" | "li") {
                element.code = true;
                self.code = Some((String::new(), self.look.language.clone()));
            } else {
                self.frame(tag, &rules);
            }
        }
        if let Some(count) = self.counts.get_mut(name) {
            *count += 1;
        } else {
            self.counts.insert(name.to_owned(), 1);
        }
        self.elements.push(element);
    }

    /// What `tag` says of its look: by what it is, by the page's rules, then
    /// by its own.
    fn rules(&self, tag: &Tag) -> Rules {
        let mut rules = Rules::default();
        let name = tag.name.as_str();
        match name {
            "b" | "strong" => rules.bold = Some(true),
            "i" | "em" => rules.italic = Some(true),
            "u" => rules.underline = Some(true),
            "s" | "del" | "strike" => rules.strike = Some(true),
            "code" | "kbd" | "samp" | "tt" => rules.mono = Some(true),
            "pre" => {
                rules.mono = Some(true);
                rules.white = Some(White::Keep);
            }
            _ => {}
        }
        self.sheet.apply(tag, &mut rules);
        if let Some(css) = tag.get("style") {
            rules.add(&Rules::read(&css));
        }
        if HIDDEN.contains(&name) || tag.has("hidden") {
            rules.hidden = Some(true);
        }
        // these are bold by themselves
        if matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "th") {
            rules.bold = None;
        }
        rules
    }

    fn restyle(&mut self, tag: &Tag, rules: &Rules) {
        let look = &mut self.look;
        look.hidden |= rules.hidden == Some(true);
        if look.hidden {
            return;
        }
        let marks = &mut look.style.marks;
        for (mark, on) in [(BOLD, rules.bold), (ITALIC, rules.italic)] {
            match on {
                Some(true) => *marks |= mark,
                Some(false) => *marks &= !mark,
                None => {}
            }
        }
        // a line drawn by an element is not taken back by one inside it
        if rules.strike == Some(true) {
            *marks |= STRIKE;
        }
        if tag.name == "a"
            && let Some(url) = tag.get("href").and_then(|url| address(&url))
        {
            look.style.link = Some(url.into());
            *marks &= !UNDERLINE;
        }
        // a link is underlined by itself
        if rules.underline == Some(true) && look.style.link.is_none() {
            *marks |= UNDERLINE;
        }
        if tag.has("data-math-inline") {
            look.written = true;
        } else if tag.name == "code" {
            *marks |= CODE;
        }
        look.white = rules.white.or(look.white);
        look.mono = rules.mono.unwrap_or(look.mono);
        look.level = rules.level.unwrap_or(look.level);
        look.marker |= rules.marker == Some(true);
        if let Some(language) = language(tag) {
            look.language = Some(language.into());
        }
        match tag.name.as_bytes() {
            [b'h', depth @ b'1'..=b'6'] => {
                look.heading = depth - b'0';
                // numbered titles say their number in words
                look.level = 0;
            }
            b"th" => look.head = true,
            b"td" => look.head = false,
            b"li" => look.level = 0,
            b"summary" => look.summary = true,
            _ => {}
        }
    }

    /// Opens the block `tag` is, if it is one that holds others.
    fn frame(&mut self, tag: &Tag, rules: &Rules) {
        let room = self.frames.len() < FRAMES;
        let name = tag.name.as_str();
        match name {
            "blockquote" if room => {
                self.frames.push(Frame::Blocks(Holder::Quote, Vec::new()));
            }
            // Markdown has them at the edge of the note only
            "details" if self.frames.iter().all(Frame::plain) && room => {
                self.frames.push(Frame::Fold(Vec::new(), Vec::new()));
            }
            "ul" | "ol" | "menu" | "dir" if room => {
                // a list right in another one goes deeper only under an item
                if matches!(self.frames.last(), Some(Frame::List(list)) if list.items.is_empty()) {
                    self.frames.pop();
                }
                let start = tag.get("start").and_then(|start| start.trim().parse().ok());
                self.frames.push(Frame::List(List {
                    first: (name == "ol").then(|| start.unwrap_or(1)),
                    items: Vec::new(),
                }));
            }
            "li" if room => {
                if !matches!(self.frames.last(), Some(Frame::List(_))) {
                    self.frames.push(Frame::List(List::default()));
                }
                let checked = tag.get("aria-checked").or_else(|| tag.get("data-checked"));
                let boxed = tag.is("role", "checkbox") || tag.has("data-checked");
                let item = Item {
                    task: boxed.then(|| checked.is_some_and(|checked| checked == "true")),
                    blocks: Vec::new(),
                };
                // Word on the web has each item in a list of its own
                let level = tag.get("data-aria-level");
                let level = level.and_then(|level| level.trim().parse().ok());
                self.frames.push(Frame::Item(item, level.unwrap_or(0)));
            }
            "table" if room => self.frames.push(Frame::Table(Table {
                layout: tag.is("role", "presentation") || tag.is("role", "none"),
                ..Table::default()
            })),
            "tr" if matches!(self.frames.last(), Some(Frame::Table(_))) => {
                let above = self.elements.last();
                let head = above.is_some_and(|above| above.name == "thead");
                let row = Row {
                    head,
                    cells: Vec::new(),
                };
                self.frames.push(Frame::Row(row, Vec::new()));
            }
            "td" | "th" => {
                if !matches!(self.frames.last(), Some(Frame::Row(..))) {
                    return;
                }
                let span = |name| {
                    let span = tag.get(name).and_then(|span| span.trim().parse().ok());
                    span.unwrap_or(1).clamp(1, 1000)
                };
                let merged = Merged {
                    wide: span("colspan"),
                    tall: span("rowspan"),
                    head: name == "th",
                };
                let own = tag.get("align").map(|own| own.trim().to_ascii_lowercase());
                let cell = Cell {
                    align: rules.align.or_else(|| align(&own?)),
                    blocks: Vec::new(),
                };
                self.frames.push(Frame::Cell(cell, merged));
            }
            _ => {}
        }
    }

    /// Closes what cannot hold `name`.
    fn make_room(&mut self, name: &str, block: bool) {
        match name {
            "li" => self.leave(&["li"], &["ul", "ol", "menu", "dir", "table"]),
            "dt" | "dd" => self.leave(&["dt", "dd"], &["dl", "table"]),
            "td" | "th" => {
                self.leave(&["td", "th"], &["tr", "table"]);
                self.stand_in("tr", &["tr"]);
            }
            "tr" => {
                self.leave(&["tr"], &["table"]);
                self.stand_in("table", &["table"]);
            }
            "tbody" | "thead" | "tfoot" => {
                self.leave(&["tbody", "thead", "tfoot", "tr"], &["table"]);
            }
            _ if block => self.leave(&["p"], &["td", "th", "table", "li", "button"]),
            _ => {}
        }
    }

    /// Closes the outermost of `names` that is open inside of `edges`.
    fn leave(&mut self, names: &[&str], edges: &[&str]) {
        if names.iter().all(|name| self.count(name) == 0) {
            return;
        }
        let mut found = None;
        for (index, element) in self.elements.iter().enumerate().rev() {
            if names.contains(&element.name.as_str()) {
                found = Some(index);
            }
            if edges.contains(&element.name.as_str()) {
                break;
            }
        }
        if let Some(index) = found {
            self.shut(index);
        }
    }

    /// Opens `name` when a piece of a table was copied without it.
    fn stand_in(&mut self, name: &str, inside: &[&str]) {
        let has = self.elements.iter().rev().find_map(|element| {
            let own = element.name.as_str();
            (inside.contains(&own) || own == "table").then(|| inside.contains(&own))
        });
        if has != Some(true) {
            self.open(&Tag::named(name));
        }
    }

    fn count(&self, name: &str) -> usize {
        self.counts.get(name).copied().unwrap_or(0)
    }

    fn close(&mut self, name: &str) {
        if name == "br" {
            return self.break_line();
        }
        if self.over > 0 {
            self.over -= 1;
            return;
        }
        if self.count(name) == 0 {
            return;
        }
        let edges: &[&str] = match name {
            "table" => &[],
            "tr" | "td" | "th" | "tbody" | "thead" | "tfoot" => &["table"],
            "li" => &["ul", "ol", "menu", "dir", "td", "th", "table"],
            _ => &["td", "th", "table"],
        };
        let inline = !BLOCKS.contains(&name);
        for (index, element) in self.elements.iter().enumerate().rev() {
            if element.name == name {
                return self.shut(index);
            }
            if edges.contains(&element.name.as_str()) || inline && element.block {
                return;
            }
        }
    }

    /// Closes every element from `index` on.
    fn shut(&mut self, index: usize) {
        while self.elements.len() > index {
            let Some(element) = self.elements.pop() else {
                return;
            };
            if let Some(count) = self.counts.get_mut(&element.name) {
                *count -= 1;
            }
            if element.code {
                self.end_code(element.name == "pre");
            } else if element.block && !self.look.hidden {
                if self.code.is_some() {
                    self.end_line();
                } else {
                    self.flush();
                }
            }
            while self.frames.len() > element.frames.max(1) {
                self.end_frame();
            }
            self.look = element.before;
        }
    }

    /// An element that holds nothing.
    fn lone(&mut self, tag: &Tag) {
        if self.quiet() {
            return;
        }
        match tag.name.as_str() {
            // the one browsers add after what was copied
            "br" if tag.is("class", "Apple-interchange-newline") => {}
            "br" => self.break_line(),
            _ if self.code.is_some() || self.rules(tag).hidden == Some(true) => {}
            "hr" => {
                self.make_room("hr", true);
                self.flush();
                self.add(Block::Rule);
            }
            "img" => self.picture(tag),
            "input" if tag.is("type", "checkbox") => {
                let ticked = tag.has("checked") || tag.is("aria-checked", "true");
                if self.line.iter().all(Span::blank) {
                    self.line.clear();
                    self.task = Some(ticked);
                }
            }
            _ => {}
        }
    }

    fn break_line(&mut self) {
        if self.quiet() {
            return;
        }
        match &mut self.code {
            Some((code, _)) => code.push('\n'),
            None => self.line.push(broken()),
        }
    }

    fn picture(&mut self, tag: &Tag) {
        let alt = tag.get("alt").unwrap_or_default();
        // an emoji drawn as a picture is that emoji
        if !alt.trim().is_empty() && !alt.contains(|c: char| c.is_ascii() || c.is_alphanumeric()) {
            return self.say(&alt);
        }
        let dot = |side: &str| tag.is(side, "1") || tag.is(side, "0");
        let source = tag.get("src").unwrap_or_default();
        let Some(url) = address(&source).filter(|_| !(dot("width") && dot("height"))) else {
            return;
        };
        // a path only leads somewhere in the note it was copied from
        if self.ours || url.starts_with("https:") || url.starts_with("http:") {
            self.write(words::picture(&alt, &url));
        }
    }

    /// Starts a new line of code, unless one just started.
    fn end_line(&mut self) {
        if let Some((code, _)) = &mut self.code
            && !code.is_empty()
            && !code.ends_with('\n')
        {
            code.push('\n');
        }
    }

    fn end_code(&mut self, pre: bool) {
        let Some((code, language)) = self.code.take() else {
            return;
        };
        let code = if pre {
            code.strip_prefix('\n').unwrap_or(&code)
        } else {
            &code
        };
        let text = code.trim_end();
        let maths = text
            .strip_prefix("$$\n")
            .and_then(|text| text.strip_suffix("\n$$"));
        if let Some(maths) = maths.filter(|_| self.ours) {
            return self.add(Block::Maths(maths.to_owned()));
        }
        if !text.is_empty() {
            let language = language.or(self.look.language.clone());
            self.add(Block::Code {
                language: language.as_deref().unwrap_or_default().to_owned(),
                text: text.to_owned(),
            });
        }
    }

    /// Ends the paragraph being read.
    fn flush(&mut self) {
        let mut line = std::mem::take(&mut self.line);
        let marker = std::mem::take(&mut self.marker);
        let mut task = self.task.take();
        if line.is_empty() && task.is_none() {
            return;
        }
        if let Some(text) = verbatim(&line) {
            return self.add(Block::Code {
                language: self.look.language.as_deref().unwrap_or_default().to_owned(),
                text,
            });
        }
        for span in &mut line {
            span.style.marks &= !VERBATIM;
        }
        let bold = |span: &Span| span.blank() || span.has(BOLD);
        if (self.look.heading > 0 || self.look.head) && line.iter().all(bold) {
            for span in &mut line {
                span.style.marks &= !BOLD;
            }
        }
        if task.is_none()
            && let Some(Frame::Item(item, _)) = self.frames.last()
            && item.blocks.is_empty()
            && item.task.is_none()
        {
            task = ticked(&mut line);
        }
        if self.look.level > 0 {
            let (first, boxed) = numbered(&marker);
            return self.loose(self.look.level, first, task.or(boxed), line);
        }
        if let Some(ticked) = task {
            match self.frames.last_mut() {
                Some(Frame::Item(item, _)) if item.blocks.is_empty() => item.task = Some(ticked),
                _ => return self.loose(1, None, task, line),
            }
        }
        if self.look.summary
            && let Some(Frame::Fold(summary, _)) = self.frames.last_mut()
        {
            summary.extend(line);
            return;
        }
        self.paragraphs(&line);
    }

    /// Adds `line` as paragraphs: Markdown has no empty line inside of one.
    fn paragraphs(&mut self, line: &[Span]) {
        let mut rows: Vec<&[Span]> = line.split(|span| span.say == Say::Break).collect();
        let empty = |row: &[Span]| row.iter().all(Span::blank);
        let solid = |span: &Span| span.text().is_some_and(|text| text.contains('\u{a0}'));
        // a line break at the end of a paragraph is not seen
        if rows.len() > 1 && rows.last().is_some_and(|last| empty(last)) {
            rows.pop();
        } else if rows.len() == 1 && empty(line) && !line.iter().any(solid) {
            return;
        }
        let mut words: Vec<Span> = Vec::new();
        let heading = self.look.heading;
        let block = |mut words: Vec<Span>| {
            neat(&mut words);
            match heading {
                0 => Block::Words(words),
                depth => Block::Heading(depth, words),
            }
        };
        for row in rows {
            if empty(row) {
                if !words.is_empty() {
                    self.add(block(std::mem::take(&mut words)));
                }
                self.add(Block::Blank);
                continue;
            }
            if !words.is_empty() {
                words.push(broken());
            }
            words.extend_from_slice(row);
        }
        if !words.is_empty() {
            self.add(block(words));
        }
    }

    fn loose(&mut self, level: u8, first: Option<u32>, task: Option<bool>, line: Vec<Span>) {
        let blocks = if line.iter().all(Span::blank) {
            Vec::new()
        } else {
            vec![Block::Words(line)]
        };
        self.add(Block::Loose(Loose {
            level: level.clamp(1, 9),
            first,
            item: Item { task, blocks },
        }));
    }

    /// Adds `block` to the one that is open.
    fn add(&mut self, block: Block) {
        for frame in self.frames.iter_mut().rev() {
            match frame {
                Frame::Blocks(_, blocks)
                | Frame::Fold(_, blocks)
                | Frame::Item(Item { blocks, .. }, _)
                | Frame::Cell(Cell { blocks, .. }, _)
                | Frame::Table(Table { before: blocks, .. }) => return blocks.push(block),
                Frame::List(list) => {
                    if let Block::Blank = block {
                        return;
                    }
                    if list.items.is_empty() {
                        list.items.push(Item::default());
                    }
                    if let Some(item) = list.items.last_mut() {
                        item.blocks.push(block);
                    }
                    return;
                }
                Frame::Row(..) => {}
            }
        }
    }

    fn end_frame(&mut self) {
        let Some(frame) = self.frames.pop() else {
            return;
        };
        match frame {
            Frame::Blocks(_, blocks) => {
                let blocks = trimmed(gathered(blocks));
                if !blocks.is_empty() {
                    self.add(Block::Quote(blocks));
                }
            }
            Frame::Fold(summary, blocks) => {
                let blocks = trimmed(gathered(blocks));
                if !blocks.is_empty() || !summary.is_empty() {
                    self.add(Block::Fold(summary, blocks));
                }
            }
            Frame::List(list) => {
                if !list.items.is_empty() {
                    self.add(Block::List(list));
                }
            }
            Frame::Item(item, level) => {
                // one with only an empty line in it was meant to be empty
                let seen = !item.blocks.is_empty() || item.task.is_some();
                let mut blocks = gathered(item.blocks);
                blocks.retain(|block| !matches!(block, Block::Blank));
                let item = Item {
                    task: item.task,
                    blocks,
                };
                match self.frames.pop() {
                    Some(Frame::List(list)) if seen && level > 0 => {
                        self.add(Block::Loose(Loose {
                            level: level.min(9),
                            first: list.first,
                            item,
                        }));
                        self.frames.push(Frame::List(list));
                    }
                    Some(Frame::List(mut list)) => {
                        list.items.extend(seen.then_some(item));
                        self.frames.push(Frame::List(list));
                    }
                    other => self.frames.extend(other),
                }
            }
            Frame::Cell(mut cell, merged) => {
                cell.blocks = gathered(cell.blocks);
                if let Some(Frame::Row(row, spans)) = self.frames.last_mut() {
                    row.cells.push(cell);
                    spans.push(merged);
                }
            }
            Frame::Row(mut row, spans) => {
                row.head |= spans.iter().all(|cell| cell.head);
                if let Some(Frame::Table(table)) = self.frames.last_mut()
                    && !row.cells.is_empty()
                {
                    table.add(row, &spans, &mut self.spare);
                }
            }
            Frame::Table(table) => {
                for block in table.done() {
                    self.add(block);
                }
            }
        }
    }
}

impl Frame {
    /// Whether what is in it starts at the edge of the note.
    fn plain(&self) -> bool {
        matches!(self, Self::Blocks(Holder::Page, _) | Self::Fold(..))
    }
}

fn broken() -> Span {
    Span {
        say: Say::Break,
        style: Style::default(),
    }
}

/// Takes the no-break spaces off the end of a paragraph, and one alone off
/// its start: browsers write a space there as one.
fn neat(words: &mut [Span]) {
    if let Some(Say::Words(text)) = words.last_mut().map(|span| &mut span.say) {
        text.truncate(text.trim_end().len());
    }
    if let Some(Say::Words(text)) = words.first_mut().map(|span| &mut span.say)
        && let Some(rest) = text.strip_prefix('\u{a0}')
        && !rest.starts_with(char::is_whitespace)
    {
        *text = rest.to_owned();
    }
}

/// `blocks` without the empty lines at both ends.
pub(super) fn trimmed(mut blocks: Vec<Block>) -> Vec<Block> {
    let blank = |block: &Block| matches!(block, Block::Blank);
    while blocks.last().is_some_and(blank) {
        blocks.pop();
    }
    let start = blocks.iter().take_while(|block| blank(block)).count();
    blocks.drain(..start);
    blocks
}

/// The text of a paragraph that is lines of code: a part of a block of code
/// is copied without the block.
fn verbatim(line: &[Span]) -> Option<String> {
    let typed = |span: &Span| span.say == Say::Break || span.has(VERBATIM) || span.blank();
    if !line.iter().all(typed) {
        return None;
    }
    let text: String = line
        .iter()
        .map(|span| span.text().unwrap_or("\n"))
        .collect();
    let text = text.trim_end().trim_start_matches('\n');
    (text.contains('\n') && line.iter().any(|span| span.has(VERBATIM)))
        .then(|| text.replace('\u{a0}', " "))
}
