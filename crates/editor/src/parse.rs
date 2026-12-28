// SPDX-License-Identifier: AGPL-3.0-or-later

//! Markdown into rows. The parser says where each piece is in the source;
//! here the marks are left out of the words and their places kept.

use std::ops::Range;
use std::sync::Arc;

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag};

use crate::rich::{Link, Rich, Style};
use crate::row::{Item, Kind, Level, Marker, Piece, Row};

/// A block of the note with nothing around it, and its rows.
#[derive(Debug, Clone)]
pub(crate) struct Block {
    pub range: Range<usize>,
    pub rows: Vec<Arc<Row>>,
}

/// What the parser found, as a tree.
struct Node<'a> {
    event: Event<'a>,
    range: Range<usize>,
    children: Vec<Node<'a>>,
}

impl<'a> Node<'a> {
    fn tag(&self) -> Option<&Tag<'a>> {
        match &self.event {
            Event::Start(tag) => Some(tag),
            _ => None,
        }
    }

    /// Whether it is words, not a block.
    fn words(&self) -> bool {
        match &self.event {
            Event::Start(tag) => matches!(
                tag,
                Tag::Emphasis
                    | Tag::Strong
                    | Tag::Strikethrough
                    | Tag::Link { .. }
                    | Tag::Image { .. }
            ),
            Event::Rule | Event::Html(_) => false,
            _ => true,
        }
    }
}

fn tree(source: &str) -> Vec<Node<'_>> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH;
    let mut open: Vec<Node> = Vec::new();
    let mut done: Vec<Node> = Vec::new();
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        let node = match event {
            Event::Start(_) => {
                open.push(Node {
                    event,
                    range,
                    children: Vec::new(),
                });
                continue;
            }
            Event::End(_) => match open.pop() {
                Some(node) => node,
                None => continue,
            },
            _ => Node {
                event,
                range,
                children: Vec::new(),
            },
        };
        match open.last_mut() {
            Some(parent) => parent.children.push(node),
            None => done.push(node),
        }
    }
    done
}

/// The blocks of `source`, in order.
pub(crate) fn blocks(source: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut end = 0;
    let nodes = tree(source);
    for node in &nodes {
        let start = line_start(source, node.range.start).max(end);
        unread(source, end..start, &mut out);
        let mut reader = Reader {
            source,
            base: start,
            rows: Vec::new(),
        };
        reader.block(node, &[]);
        // a list's own end is past the empty lines under it
        end = reader
            .rows
            .last()
            .map_or_else(|| ended(source, &node.range), |row| row.lines.end + start);
        out.push(Block {
            range: start..end,
            rows: reader.rows.into_iter().map(Arc::new).collect(),
        });
    }
    unread(source, end..source.len(), &mut out);
    out
}

/// What the parser takes in without a word, the address of a link defined
/// apart (`[name]: address`): shown as written, or nobody would know of it.
fn unread(source: &str, range: Range<usize>, out: &mut Vec<Block>) {
    let text = &source[range.clone()];
    // the last lines of a quote can be only its signs
    if text.chars().all(|c| c.is_whitespace() || c == '>') {
        return;
    }
    let start = line_start(source, range.start + text.len() - text.trim_start().len());
    let end = range.start + text.trim_end().len();
    let mut reader = Reader {
        source,
        base: start,
        rows: Vec::new(),
    };
    reader.shown_as(Kind::Block, &[], start..end, true);
    out.push(Block {
        range: start..end,
        rows: reader.rows.into_iter().map(Arc::new).collect(),
    });
}

/// Where a node's last line ends, its line break left out.
fn ended(source: &str, range: &Range<usize>) -> usize {
    let text = &source[range.clone()];
    range.start + text.strip_suffix('\n').unwrap_or(text).len()
}

fn line_start(source: &str, at: usize) -> usize {
    source[..at].rfind('\n').map_or(0, |found| found + 1)
}

fn line_end(source: &str, at: usize) -> usize {
    source[at..]
        .find('\n')
        .map_or(source.len(), |found| at + found)
}

/// What comes after the first line of the items it is in.
fn later_lines(levels: &mut [Level]) {
    for level in levels {
        if let Level::Item(item) = level {
            item.first = false;
        }
    }
}

struct Reader<'a> {
    source: &'a str,
    /// Where the block starts, every place in a row counts from it.
    base: usize,
    rows: Vec<Row>,
}

impl Reader<'_> {
    fn block(&mut self, node: &Node, levels: &[Level]) {
        let place = node.range.start..ended(self.source, &node.range);
        match node.tag() {
            // `$$` around lines of their own
            Some(Tag::Paragraph)
                if matches!(node.children.as_slice(),
                    [math] if matches!(math.event, Event::DisplayMath(_))) =>
            {
                self.shown_as(Kind::Block, levels, place, true);
            }
            Some(Tag::Paragraph) => self.text(Kind::Paragraph, levels, &node.children, place),
            Some(Tag::Heading { level, .. }) => {
                self.heading(*level, levels, &node.children, place);
            }
            Some(Tag::BlockQuote(_)) => {
                let mut inside = levels.to_vec();
                inside.push(Level::Quote);
                if node.children.is_empty() {
                    let end = line_end(self.source, place.start);
                    return self.empty(Kind::Paragraph, &inside, end);
                }
                self.quote(&node.children, &inside, place);
            }
            Some(Tag::List(_)) => self.list(&node.children, levels),
            _ if node.event == Event::Rule => self.divider(levels, place),
            _ => {
                // the spaces that make a block of code are part of it
                let line = line_start(self.source, place.start);
                let own = line + inset(&self.source[line..place.start], levels);
                let start = if self.source[own..place.start].trim().is_empty() {
                    own
                } else {
                    place.start
                };
                self.shown_as(Kind::Block, levels, start..place.end, true);
            }
        }
    }

    fn list(&mut self, items: &[Node], levels: &[Level]) {
        // a blank line between two of its items
        let loose = items
            .iter()
            .take(items.len().saturating_sub(1))
            .any(|item| {
                let text = &self.source[item.range.clone()];
                text[text.trim_end().len()..].matches('\n').count() > 1
            });
        let mut levels = levels.to_vec();
        for item in items {
            self.item(item, loose, levels.clone());
            later_lines(&mut levels);
        }
    }

    /// The blocks inside an item: only the first of them is on the line of
    /// the markers before it. Words with no paragraph around them are one.
    fn inside(&mut self, nodes: &[Node], levels: &[Level]) {
        let mut levels = levels.to_vec();
        let mut at = 0;
        while let Some(node) = nodes.get(at) {
            if node.words() {
                let count = nodes[at..].iter().take_while(|node| node.words()).count();
                let words = &nodes[at..at + count];
                let end = words.last().map_or(node.range.end, |last| last.range.end);
                match words {
                    [math] if matches!(math.event, Event::DisplayMath(_)) => {
                        self.shown_as(Kind::Block, &levels, math.range.clone(), true);
                    }
                    _ => self.text(Kind::Paragraph, &levels, words, node.range.start..end),
                }
                at += count;
            } else {
                self.block(node, &levels);
                at += 1;
            }
            later_lines(&mut levels);
        }
    }

    /// The rows of a quote, with its empty lines, counted as the note's own
    /// are (see `Document`).
    fn quote(&mut self, nodes: &[Node], levels: &[Level], place: Range<usize>) {
        let mut levels = levels.to_vec();
        let mut from = place.start;
        for index in 0..=nodes.len() {
            let next = nodes.get(index);
            let to = next.map_or(place.end, |next| next.range.start).max(from);
            let mut starts = vec![from];
            starts.extend(
                self.source[from..to]
                    .match_indices('\n')
                    .map(|(at, _)| from + at + 1),
            );
            let breaks = starts.len() - 1;
            let (skip, count) = match (index, next) {
                (0, _) => (0, breaks / 2),
                (_, Some(_)) => (2, breaks.saturating_sub(2) / 2),
                (_, None) => (2, breaks / 2),
            };
            for blank in 0..count {
                let line = starts[skip + 2 * blank];
                let end = line_end(self.source, line);
                let at = if line == place.start {
                    end
                } else {
                    line + inset(&self.source[line..end], &levels)
                };
                self.empty(Kind::Paragraph, &levels, at);
                later_lines(&mut levels);
                if let Some(row) = self.rows.last_mut() {
                    row.lines.end = end - self.base;
                }
            }
            if let Some(node) = next {
                self.block(node, &levels);
                later_lines(&mut levels);
            }
            if let Some(last) = self.rows.last() {
                from = from.max(last.lines.end + self.base);
            }
        }
    }

    fn item(&mut self, item: &Node, loose: bool, mut levels: Vec<Level>) {
        let spaces = self.source[item.range.clone()]
            .bytes()
            .take_while(|b| *b == b' ')
            .count();
        let start = item.range.start + spaces;
        // how far the marker itself is set in, more than its list needs
        let first_line = line_start(self.source, start);
        let own = first_line + inset(&self.source[first_line..start], &levels);
        let lead = &self.source[own..start];
        let lead = if lead.trim().is_empty() {
            lead.len()
        } else {
            0
        };
        let (task, children) = match item.children.as_slice() {
            [first, rest @ ..] if matches!(first.event, Event::TaskListMarker(_)) => {
                (Some(first.event == Event::TaskListMarker(true)), rest)
            }
            children => (None, children),
        };
        // in a list with blank lines the checkbox is inside the paragraph
        let inner = children
            .first()
            .and_then(|first| match first.children.first() {
                Some(node) if first.tag() == Some(&Tag::Paragraph) => match node.event {
                    Event::TaskListMarker(ticked) => Some(ticked),
                    _ => None,
                },
                _ => None,
            });
        let line = &self.source[start..line_end(self.source, start)];
        let digits = line.bytes().take_while(u8::is_ascii_digit).count();
        let sign = line[digits..].chars().next().unwrap_or('-');
        let marker = match line[..digits].parse() {
            Ok(number) => Marker::Number(number, sign),
            Err(_) => Marker::Bullet(sign),
        };
        let after = &line[(digits + 1).min(line.len())..];
        let spaces = after.bytes().take_while(|b| *b == b' ').count();
        // a marker with nothing after it, not even a space, is still text
        // being typed: `-` may go on to `-5`
        if children.is_empty() && after.is_empty() {
            return self.shown_as(Kind::Paragraph, &levels, start..start + line.len(), false);
        }
        let bare = after.trim().is_empty();
        let nothing = bare || task.is_some() && after.trim().len() == 3;
        levels.push(Level::Item(Item {
            id: start - self.base,
            marker,
            task: task.or(inner),
            first: true,
            loose,
            lead,
            width: lead + digits + 1 + if bare || spaces > 4 { 1 } else { spaces.max(1) },
        }));
        if children.is_empty() {
            return self.empty(Kind::Paragraph, &levels, start + line.len());
        }
        // nothing on the line of the marker, and a list or a block under it
        let below = children.first().is_some_and(|first| {
            !first.words()
                && first.tag() != Some(&Tag::Paragraph)
                && first.range.start > start + line.len()
        });
        if nothing && below {
            self.empty(Kind::Paragraph, &levels, start + line.len());
            later_lines(&mut levels);
        }
        self.inside(children, &levels);
    }

    fn heading(
        &mut self,
        level: HeadingLevel,
        levels: &[Level],
        nodes: &[Node],
        place: Range<usize>,
    ) {
        let kind = Kind::Heading(level as u8);
        let end = line_end(self.source, place.start);
        let line = &self.source[place.start..end];
        // no space yet, `#` may go on to `#tag`
        if nodes.is_empty() && line.bytes().all(|b| b == b'#') {
            return self.shown_as(Kind::Paragraph, levels, place, false);
        }
        if nodes.is_empty() {
            return self.empty(kind, levels, end);
        }
        self.text(kind, levels, nodes, place);
    }

    /// A row with no words, its text to come at `at`.
    fn empty(&mut self, kind: Kind, levels: &[Level], at: usize) {
        self.rows.push(Row {
            kind,
            levels: levels.to_vec(),
            rich: Rich::default(),
            lines: line_start(self.source, at) - self.base..at - self.base,
            inline: at - self.base..at - self.base,
            pieces: Vec::new(),
        });
    }

    fn divider(&mut self, levels: &[Level], place: Range<usize>) {
        self.empty(Kind::Divider, levels, place.end);
        if let Some(row) = self.rows.last_mut() {
            row.inline.start = place.start - self.base;
        }
    }

    /// A row shown as it is written.
    fn shown_as(&mut self, kind: Kind, levels: &[Level], place: Range<usize>, raw: bool) {
        let style = Style {
            raw,
            ..Style::default()
        };
        let mut rich = Rich::default();
        let mut pieces = Vec::new();
        let mut at = place.start;
        for (index, line) in self.source[place.clone()].split_inclusive('\n').enumerate() {
            let skip = if index == 0 { 0 } else { inset(line, levels) };
            let from = rich.len();
            rich.push(&line[skip..], &style);
            pieces.push(Piece {
                shown: from..rich.len(),
                source: at + skip - self.base,
            });
            at += line.len();
        }
        self.rows.push(Row {
            kind,
            levels: levels.to_vec(),
            rich,
            lines: line_start(self.source, place.start) - self.base..place.end - self.base,
            inline: place.start - self.base..place.end - self.base,
            pieces,
        });
    }

    /// A row of styled words.
    fn text(&mut self, kind: Kind, levels: &[Level], nodes: &[Node], place: Range<usize>) {
        // where the row starts, not its first words: those leave out the
        // `\` of an escaped sign
        let start = if let Kind::Heading(_) = kind {
            let line = &self.source[place.start..place.end];
            let marks = line.trim_start_matches('#');
            let words = marks.trim_start_matches([' ', '\t']);
            place.start + line.len() - words.len()
        } else if let Some(checkbox) = nodes
            .first()
            .filter(|node| matches!(node.event, Event::TaskListMarker(_)))
        {
            let words = self.source[checkbox.range.end..].trim_start_matches([' ', '\t']);
            self.source.len() - words.len()
        } else if self.source[..place.start].ends_with('\\') {
            // the parser starts the words of an item at the first one
            place.start - 1
        } else {
            place.start
        };
        let mut end = nodes.last().map_or(place.end, |node| node.range.end);
        let mut words = Words {
            source: self.source,
            base: self.base,
            rich: Rich::default(),
            pieces: Vec::new(),
        };
        words.nodes(nodes, &Style::default(), true);
        // spaces at the end of the last line are not Markdown's to keep, but
        // the next word is about to be typed after them
        let line = line_end(self.source, end);
        if kind == Kind::Paragraph || self.source[end..line].trim().is_empty() {
            let spaces = self.source[end..line]
                .bytes()
                .take_while(|b| matches!(b, b' ' | b'\t'))
                .count();
            words.plain(end, end + spaces, &Style::default(), true);
            end += spaces;
        }
        // how other apps, and the first versions of this one, keep an empty line
        if words.rich.text() == "\u{a0}" {
            words.rich = Rich::default();
            words.pieces.clear();
        }
        words.rich = addresses(&words.rich);
        self.rows.push(Row {
            kind,
            levels: levels.to_vec(),
            rich: words.rich,
            lines: line_start(self.source, place.start) - self.base..place.end.max(end) - self.base,
            inline: start - self.base..end - self.base,
            pieces: words.pieces,
        });
    }
}

/// How much of a later line of a block belongs to what it is in.
pub(crate) fn inset(line: &str, levels: &[Level]) -> usize {
    let mut at = 0;
    for level in levels {
        let rest = &line[at..];
        let spaces = rest.bytes().take_while(|b| *b == b' ').count();
        match level {
            Level::Quote if rest[spaces..].starts_with('>') => {
                at += spaces + 1;
                if line[at..].starts_with(' ') {
                    at += 1;
                }
            }
            Level::Quote => {}
            Level::Item(item) => at += spaces.min(item.width),
        }
    }
    at
}

struct Words<'a> {
    source: &'a str,
    base: usize,
    rich: Rich,
    pieces: Vec<Piece>,
}

impl Words<'_> {
    fn nodes(&mut self, nodes: &[Node], style: &Style, open: bool) {
        for node in nodes {
            self.node(node, style, open);
        }
    }

    /// `open`: no mark is open around it.
    fn node(&mut self, node: &Node, style: &Style, open: bool) {
        let mut style = style.clone();
        match &node.event {
            Event::Text(text) if **text == self.source[node.range.clone()] => {
                self.plain(node.range.start, node.range.end, &style, open);
            }
            // `&amp;`
            Event::Text(text) => self.rich.push(text, &style),
            Event::Start(Tag::Strong) => {
                style.bold = true;
                self.nodes(&node.children, &style, false);
            }
            Event::Start(Tag::Emphasis) => {
                style.italic = true;
                self.nodes(&node.children, &style, false);
            }
            // one tilde is only a tilde, as the rest of Ficelle reads it
            Event::Start(Tag::Strikethrough)
                if !self.source[node.range.clone()].starts_with("~~") =>
            {
                self.plain(node.range.start, node.range.start + 1, &style, open);
                self.nodes(&node.children, &style, open);
                self.plain(node.range.end - 1, node.range.end, &style, open);
            }
            Event::Start(Tag::Strikethrough) => {
                style.strike = true;
                self.nodes(&node.children, &style, false);
            }
            Event::Start(Tag::Link {
                dest_url, title, ..
            }) => {
                style.link = Some(Arc::new(Link {
                    url: dest_url.to_string(),
                    title: title.to_string(),
                    bare: false,
                }));
                self.nodes(&node.children, &style, false);
            }
            Event::Code(code) => {
                style.code = true;
                self.rich.push(code, &style);
            }
            Event::SoftBreak | Event::HardBreak => self.rich.push("\n", &style),
            Event::TaskListMarker(_) => {}
            // an image, a tag, maths, a footnote: shown as written for now
            _ => {
                style.raw = true;
                for (index, line) in self.source[node.range.clone()].split('\n').enumerate() {
                    if index > 0 {
                        self.rich.push("\n", &style);
                    }
                    let own = if index > 0 {
                        line.trim_start_matches([' ', '>', '\t'])
                    } else {
                        line
                    };
                    self.rich.push(own, &style);
                }
            }
        }
    }

    /// The same words in the note and on screen.
    fn plain(&mut self, from: usize, to: usize, style: &Style, open: bool) {
        if from == to {
            return;
        }
        let shown = self.rich.len();
        self.rich.push(&self.source[from..to], style);
        if !open {
            return;
        }
        let source = from - self.base;
        match self.pieces.last_mut() {
            Some(last) if last.shown.end == shown && last.source + last.shown.len() == source => {
                last.shown.end = self.rich.len();
            }
            _ => self.pieces.push(Piece {
                shown: shown..self.rich.len(),
                source,
            }),
        }
    }
}

/// Web addresses written bare are links.
fn addresses(rich: &Rich) -> Rich {
    let mut out = rich.clone();
    for (range, style) in rich.stretches() {
        if style.link.is_some() || style.code || style.raw {
            continue;
        }
        let text = &rich.text()[range.clone()];
        let mut from = 0;
        while let Some(found) = text[from..].find("http") {
            let start = from + found;
            let rest = &text[start..];
            from = start + 4;
            let scheme = ["https://", "http://"]
                .into_iter()
                .find(|s| rest.starts_with(s));
            let inside_word = text[..start].ends_with(|c: char| c.is_alphanumeric());
            let Some(scheme) = scheme.filter(|_| !inside_word) else {
                continue;
            };
            let mut url = &rest[..rest
                .find(|c: char| c.is_whitespace() || c == '<')
                .unwrap_or(rest.len())];
            // a sentence's own signs are not the address's, nor a bracket
            // that was opened before it
            loop {
                let shorter =
                    url.trim_end_matches(['?', '!', '.', ',', ':', ';', '*', '_', '~', '\'', '"']);
                let shorter = match shorter.strip_suffix(')') {
                    Some(inner) if shorter.matches(')').count() > shorter.matches('(').count() => {
                        inner
                    }
                    _ => shorter,
                };
                if shorter == url {
                    break;
                }
                url = shorter;
            }
            if url.len() <= scheme.len() {
                continue;
            }
            let link = Arc::new(Link {
                url: url.to_owned(),
                title: String::new(),
                bare: true,
            });
            let at = range.start + start;
            out = out.restyled(at..at + url.len(), |style| style.link = Some(link.clone()));
            from = start + url.len();
        }
    }
    out
}
