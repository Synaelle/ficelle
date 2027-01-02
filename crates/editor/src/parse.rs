// SPDX-License-Identifier: AGPL-3.0-or-later

//! Markdown into rows. The parser says where each piece is in the source;
//! here the marks are left out of the words and their places kept.

mod fold;
mod links;
mod table;
mod words;

use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use pulldown_cmark::{BrokenLink, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag};

pub(crate) use fold::{Fold, folds};
pub(crate) use links::Links;

use crate::rich::{Rich, Style};
use crate::row::{Callout, Grid, Item, Kind, Level, Marker, Piece, Row};
use crate::write::marks_before;
use links::{named, unmarked};
use words::{Words, addresses};

/// A block of the note with nothing around it, and its rows.
#[derive(Debug, Clone)]
pub(crate) struct Block {
    pub range: Range<usize>,
    pub rows: Vec<Arc<Row>>,
}

impl Block {
    /// Whether it is a folded section.
    pub fn fold(&self) -> bool {
        self.rows
            .first()
            .is_some_and(|row| row.kind == Kind::Summary && row.levels.len() == 1)
    }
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

pub(crate) const OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_FOOTNOTES)
    .union(Options::ENABLE_MATH);

fn tree<'a>(source: &'a str, links: &Links) -> Vec<Node<'a>> {
    let mut elsewhere = |link: BrokenLink<'a>| {
        let (url, title) = links.known.get(&named(&link.reference))?;
        Some((url.clone().into(), title.clone().into()))
    };
    let parser = Parser::new_with_broken_link_callback(source, OPTIONS, Some(&mut elsewhere));
    let mut open: Vec<Node> = Vec::new();
    let mut done: Vec<Node> = Vec::new();
    for (event, range) in parser.into_offset_iter() {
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
    blocks_in(source, 0..source.len(), &folds(source), &Links::of(source))
}

/// The blocks of a part of `source` that cuts none in two. `folds` are the
/// sections in it.
pub(crate) fn blocks_in(
    source: &str,
    range: Range<usize>,
    folds: &[Fold],
    links: &Links,
) -> Vec<Block> {
    let mut out = Vec::new();
    let mut end = range.start;
    for fold in folds {
        stretch(source, end..fold.range.start, links, &mut out);
        end = fold.range.end;
        out.push(folded(source, fold, links));
    }
    stretch(source, end..range.end, links, &mut out);
    out
}

/// The lines of `source`, each a block of its own shown as written: how the
/// raw view reads a note.
pub(crate) fn lines(source: &str) -> Vec<Block> {
    let style = Style {
        raw: true,
        ..Style::default()
    };
    let mut start = 0;
    source
        .split('\n')
        .map(|line| {
            let from = start;
            start += line.len() + 1;
            let line = line.strip_suffix('\r').unwrap_or(line);
            let range = from..from + line.len();
            let row = Row {
                kind: Kind::Source,
                rich: Rich::new(line, style.clone()),
                lines: 0..line.len(),
                inline: 0..line.len(),
                pieces: vec![Piece {
                    shown: 0..line.len(),
                    source: 0,
                }],
                ..Row::blank(0)
            };
            Block {
                range,
                rows: vec![Arc::new(row)],
            }
        })
        .collect()
}

/// One line of words as it reads, nothing in it starting a block.
pub(crate) fn inline(source: &str) -> Rich {
    words::alone(source, 0, false, &Links::default()).0
}

/// `source` as the parser is to read it, and the first lines of its callouts:
/// those would go on in what is under them. Spaces in their place leave every
/// other one where it was.
fn readable(source: &str) -> (Cow<'_, str>, Vec<Head>) {
    let mut read = unmarked(source);
    let mut heads = Vec::new();
    // one in another is only found once the first line of that is no more
    while read.contains("[!") {
        let mut found = Vec::new();
        callouts(&read, &tree(&read, &Links::default()), &mut found);
        if found.is_empty() {
            break;
        }
        for head in &found {
            let line = head.mark.start..head.end;
            let spaces = " ".repeat(line.len());
            read.to_mut().replace_range(line, &spaces);
        }
        heads.append(&mut found);
    }
    (read, heads)
}

/// The blocks of a part of `source` with no folded section in it.
fn stretch(source: &str, range: Range<usize>, links: &Links, out: &mut Vec<Block>) {
    let first = out.len();
    let source = &source[range.clone()];
    let mut end = 0;
    let (read, heads) = readable(source);
    let nodes = tree(&read, links);

    for node in &nodes {
        let start = line_start(source, node.range.start).max(end);
        unread(source, end..start, out);
        let mut reader = Reader {
            source,
            links,
            base: start,
            heads: &heads,
            rows: Vec::new(),
        };
        reader.block(node, &[]);
        // a list's own end is past the empty lines under it
        end = reader.rows.last().map_or_else(
            || ended(source, &node.range),
            |row| row.lines.end + row.after + start,
        );
        out.push(Block {
            range: start..end,
            rows: reader.rows.into_iter().map(Arc::new).collect(),
        });
    }
    unread(source, end..source.len(), out);
    for block in &mut out[first..] {
        block.range = block.range.start + range.start..block.range.end + range.start;
    }
}

/// A folded section, its first line and the blocks in it.
fn folded(source: &str, fold: &Fold, links: &Links) -> Block {
    let base = fold.range.start;
    let own = |at: usize| at - base;
    let level = Level::Fold(0);
    let (rich, pieces) = words::alone(
        &source[fold.summary.clone()],
        own(fold.summary.start),
        false,
        links,
    );
    let first = Row {
        kind: Kind::Summary,
        levels: vec![level.clone()],
        rich,
        inline: own(fold.summary.start)..own(fold.summary.end),
        lines: 0..own(fold.body.start),
        pieces,
        ..Row::blank(0)
    };
    let mut rows = vec![first.clone()];
    let body = &source[fold.body.clone()];
    let mut end = 0;
    let inside = blocks_in(body, 0..body.len(), &folds(body), links);
    for (index, block) in inside.iter().enumerate() {
        let above = index
            .checked_sub(1)
            .and_then(|above| inside[above].rows.last());
        let above = above.map_or(&first, |above| &**above);
        let under = Under::Block(&body[block.range.clone()]);
        for at in blanks(body, end..block.range.start, Some(above), under) {
            rows.push(Row::blank(0).lower(at + own(fold.body.start)));
        }
        for row in &block.rows {
            let mut row = (**row)
                .clone()
                .lower(block.range.start + own(fold.body.start));
            // two sections or callouts of the body can have the same number
            for level in &mut row.levels {
                level.renumber(|id| id + block.range.start + index + 1);
            }
            rows.push(row);
        }
        end = block.range.end;
    }
    let above = inside.last().and_then(|block| block.rows.last());
    let above = above.map_or(&first, |above| &**above);
    for at in blanks(body, end..body.len(), Some(above), Under::Close) {
        rows.push(Row::blank(0).lower(at + own(fold.body.start)));
    }
    for row in &mut rows[1..] {
        row.levels.insert(0, level.clone());
    }
    // what closes it is the last row's
    if let Some(last) = rows.last_mut() {
        last.after = fold.range.end - base - last.lines.end;
    }
    Block {
        range: fold.range.clone(),
        rows: rows.into_iter().map(Arc::new).collect(),
    }
}

/// What is under some empty lines.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Under<'a> {
    /// A block, its Markdown.
    Block(&'a str),
    /// The end of what they are in.
    End,
    /// The tag that closes a section, which needs an empty line above it.
    Close,
}

/// An empty line that says so, as other apps and the first versions of this
/// one keep it. It needs one that is quite empty on each side.
fn says_empty(text: &str) -> bool {
    matches!(
        text.trim_matches([' ', '\t', '\r', '\n']),
        "&nbsp;" | "\u{a0}"
    )
}

/// Which of the lines that `breaks` line breaks make are empty rows, under
/// the row `above`.
fn empty_lines(breaks: usize, above: Option<&Row>, under: Under) -> Range<usize> {
    let skip = match above {
        None => 0,
        // in the section, not under its end
        Some(above) if above.kind == Kind::Summary && above.after == 0 => 2,
        Some(above) if above.held() => 2,
        Some(_) => 1,
    };
    let count = match under {
        Under::Block(text) => {
            let room = above.is_some() && says_empty(text);
            breaks.saturating_sub(skip + usize::from(room))
        }
        Under::End => (breaks + 1).saturating_sub(skip),
        Under::Close => breaks.saturating_sub(skip + 1),
    };
    skip..skip + count
}

/// Where the empty rows in `gap` are, under the row `above`.
pub(crate) fn blanks(
    source: &str,
    gap: Range<usize>,
    above: Option<&Row>,
    under: Under,
) -> Vec<usize> {
    let mut starts = vec![gap.start];
    let breaks = source[gap.clone()].match_indices('\n');
    starts.extend(breaks.map(|(at, _)| gap.start + at + 1));
    empty_lines(starts.len() - 1, above, under)
        .map(|line| starts[line])
        .collect()
}

/// The first line of a callout.
struct Head {
    /// Where the quote starts.
    quote: usize,
    /// `[!note]`, with the sign after it.
    mark: Range<usize>,
    kind: Arc<str>,
    /// Where its line ends.
    end: usize,
}

/// The quotes that are callouts.
fn callouts(source: &str, nodes: &[Node], out: &mut Vec<Head>) {
    for node in nodes {
        if let Some(Tag::BlockQuote(_)) = node.tag() {
            let start = node.range.start;
            let end = line_end(source, start);
            let line = source[start..end].trim_start_matches([' ', '\t']);
            let line = line.strip_prefix('>').unwrap_or_default();
            let own = line.trim_start_matches(' ');
            if line.len() - own.len() < 5
                && let Some((name, _)) = own.strip_prefix("[!").and_then(|own| own.split_once(']'))
                && !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
            {
                let from = end - own.len();
                let mut to = from + name.len() + 3;
                to += usize::from(source[to..end].starts_with(['+', '-']));
                out.push(Head {
                    quote: start,
                    mark: from..to,
                    kind: name.to_lowercase().into(),
                    end,
                });
            }
        }
        callouts(source, &node.children, out);
    }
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
        links: &Links::default(),
        base: start,
        heads: &[],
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
    range.start + unbroken(&source[range.clone()]).len()
}

/// `line` without the line break at its end, `\r\n` in a file from Windows.
fn unbroken(line: &str) -> &str {
    match line.strip_suffix('\n') {
        Some(line) => line.strip_suffix('\r').unwrap_or(line),
        None => line,
    }
}

fn line_start(source: &str, at: usize) -> usize {
    source[..at].rfind('\n').map_or(0, |found| found + 1)
}

fn line_end(source: &str, at: usize) -> usize {
    source[at..].find('\n').map_or(source.len(), |found| {
        at + unbroken(&source[at..=at + found]).len()
    })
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
    links: &'a Links,
    /// Where the block starts, every place in a row counts from it.
    base: usize,
    heads: &'a [Head],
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
                self.shown_as(Kind::Math, levels, place, true);
            }
            Some(Tag::Paragraph) => self.text(Kind::Paragraph, levels, &node.children, place),
            Some(Tag::Heading { level, .. }) => {
                self.heading(*level, levels, &node.children, place);
            }
            Some(Tag::BlockQuote(_)) => {
                let heads = self.heads;
                if let Some(head) = heads.iter().find(|head| head.quote == node.range.start) {
                    return self.callout(head, &node.children, levels, place);
                }
                let mut inside = levels.to_vec();
                inside.push(Level::Quote);
                self.quote(&node.children, &inside, place, (true, false));
            }
            Some(Tag::Table(_)) => self.table(levels, place),
            Some(Tag::CodeBlock(kind)) => self.code(kind, levels, place),
            Some(Tag::FootnoteDefinition(label)) => {
                self.note(label, &node.children, levels, place);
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
            if let Some(count) = self.fold(&nodes[at..], &levels) {
                at += count;
            } else if node.words() {
                let count = nodes[at..].iter().take_while(|node| node.words()).count();
                let words = &nodes[at..at + count];
                let end = words.last().map_or(node.range.end, |last| last.range.end);
                match words {
                    [math] if matches!(math.event, Event::DisplayMath(_)) => {
                        self.shown_as(Kind::Math, &levels, math.range.clone(), true);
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
    /// are (see `Document`). `edges`: its first row is where it starts, and
    /// something that closes it comes after its last.
    fn quote(
        &mut self,
        nodes: &[Node],
        levels: &[Level],
        place: Range<usize>,
        edges: (bool, bool),
    ) {
        let (first, closed) = edges;
        let mut levels = levels.to_vec();
        let mut from = place.start;
        let mut index = 0;
        loop {
            let next = nodes.get(index);
            let to = next.map_or(place.end, |next| next.range.start).max(from);
            let mut starts = vec![from];
            starts.extend(
                self.source[from..to]
                    .match_indices('\n')
                    .map(|(at, _)| from + at + 1),
            );
            let under = match next {
                Some(next) => Under::Block(&self.source[next.range.clone()]),
                None if closed => Under::Close,
                None => Under::End,
            };
            let above = self.rows.last().filter(|_| !first || index > 0);
            for blank in empty_lines(starts.len() - 1, above, under) {
                let line = starts[blank];
                let end = line_end(self.source, line);
                let at = if first && line == place.start {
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
            let Some(node) = next else {
                // the signs of lines with nothing on them go with the last one
                if let Some(last) = self.rows.last_mut().filter(|_| !closed) {
                    let end = (place.end - self.base).saturating_sub(last.lines.end);
                    last.after = last.after.max(end);
                }
                return;
            };
            index += self.fold(&nodes[index..], &levels).unwrap_or_else(|| {
                self.block(node, &levels);
                1
            });
            later_lines(&mut levels);
            if let Some(last) = self.rows.last() {
                from = from.max(last.lines.end + last.after + self.base);
            }
        }
    }

    /// A folded section in a list or a quote, when the first of `nodes` opens
    /// one. Gives back how many of them it is made of.
    fn fold(&mut self, nodes: &[Node], levels: &[Level]) -> Option<usize> {
        let html = |node: &Node| match node.tag() {
            Some(Tag::HtmlBlock) => &self.source[node.range.clone()],
            _ => "",
        };
        let [node, rest @ ..] = nodes else {
            return None;
        };
        let text = html(node);
        let (summary, end) = Some(text)
            .filter(|text| fold::opens(text))
            .and_then(fold::head)?;
        let under = text[end..].trim_start_matches(|c: char| c == '>' || c.is_whitespace());
        // with nothing in it, not even an empty line, it is all in one
        let bare = fold::closes(under);
        if !bare && !under.is_empty() {
            return None;
        }
        let mut depth = 1;
        let close = rest.iter().position(|node| {
            let text = html(node);
            if fold::opens(text) {
                depth += 1;
            } else if fold::closes(text) {
                depth -= 1;
            }
            depth == 0
        });
        let close = if bare { 0 } else { close? };
        let start = node.range.start;
        let words = summary.start + start..summary.end + start;
        let own = words.start - self.base..words.end - self.base;
        let (rich, pieces) = words::alone(&self.source[words], own.start, false, self.links);
        let mut levels = levels.to_vec();
        levels.push(Level::Fold(start - self.base));
        self.rows.push(Row {
            kind: Kind::Summary,
            levels: levels.clone(),
            rich,
            lines: line_start(self.source, start) - self.base..start + end - self.base,
            inline: own,
            pieces,
            ..Row::blank(0)
        });
        later_lines(&mut levels);
        let last = if bare { node } else { &rest[close] };
        if !bare {
            self.quote(
                &rest[..close],
                &levels,
                start + end..last.range.start,
                (false, true),
            );
        }
        let end = ended(self.source, &last.range) - self.base;
        if let Some(row) = self.rows.last_mut() {
            row.after = end - row.lines.end;
        }
        Some(if bare { 1 } else { close + 2 })
    }

    /// A callout. Its first line is a row, what is under it is a quote.
    fn callout(&mut self, head: &Head, nodes: &[Node], levels: &[Level], place: Range<usize>) {
        let mut levels = levels.to_vec();
        levels.push(Level::Callout(Callout {
            id: head.quote - self.base,
            kind: head.kind.clone(),
            mark: self.source[head.mark.clone()].into(),
        }));
        let after = &self.source[head.mark.end..head.end];
        let start = head.end - after.trim_start().len();
        let (rich, pieces) = words::alone(
            &self.source[start..head.end],
            start - self.base,
            false,
            self.links,
        );
        self.rows.push(Row {
            kind: Kind::Title,
            levels: levels.clone(),
            rich,
            lines: line_start(self.source, place.start) - self.base..head.end - self.base,
            inline: start - self.base..head.end - self.base,
            pieces,
            ..Row::blank(0)
        });
        later_lines(&mut levels);
        // only what is on the lines under it
        if let Some(line) = self.source[head.end..place.end].find('\n') {
            let under = head.end + line + 1..place.end;
            self.quote(nodes, &levels, under, (true, false));
        }
    }

    /// The text of a footnote: its label stands before it as a list's marker.
    fn note(&mut self, label: &str, nodes: &[Node], levels: &[Level], place: Range<usize>) {
        let mut item = Item::new(place.start - self.base, Marker::Note, None);
        item.label = Some(label.into());
        item.width = 4;
        let mut levels = levels.to_vec();
        levels.push(Level::Item(item));
        if nodes.is_empty() {
            let end = line_end(self.source, place.start);
            return self.empty(Kind::Paragraph, &levels, end);
        }
        let first = self.rows.len();
        self.inside(nodes, &levels);
        self.starts_at(first, place.start);
    }

    /// The lines of a block of code, without the fences.
    fn code(&mut self, kind: &CodeBlockKind, levels: &[Level], place: Range<usize>) {
        let CodeBlockKind::Fenced(word) = kind else {
            // each line is set in by four spaces more
            let line = line_start(self.source, place.start);
            let mut own = line + inset(&self.source[line..place.end], levels);
            // on the line of an item's marker, one space past it
            let before = self.source[own..place.start].trim_end();
            if !before.is_empty() {
                own += before.len() + 1;
            }
            self.shown_as(Kind::Code, levels, own..place.end, false);
            return self.set_out(4);
        };
        let lines = line_start(self.source, place.start)..place.end;
        let fence = &self.source[place.start..];
        let sign = &fence[..1];
        let long = fence.len() - fence.trim_start_matches(sign).len();
        let first = line_end(self.source, place.start).min(place.end);
        let last = line_start(self.source, place.end).max(place.start);
        let closing = self.source[last..place.end].trim_start_matches([' ', '>', '\t']);
        let closed = last > first
            && closing.trim_end().len() >= long
            && closing.trim_end().trim_start_matches(sign).is_empty();
        // up to the line break before the fence that closes it
        let end = if closed {
            place.start + unbroken(&self.source[place.start..last]).len()
        } else {
            place.end
        };
        let start = self.source[first..]
            .find('\n')
            .map_or(place.end, |at| first + at + 1);
        if start > end {
            // not one line in it
            self.empty(Kind::Code, levels, first);
        } else {
            let own = start + inset(&self.source[start..end], levels);
            self.shown_as(Kind::Code, levels, own..end, false);
            // as far in as its fence is no more than its item needs
            let line = line_start(self.source, place.start);
            let before = &self.source[line..place.start];
            let extra = &before[inset(before, levels)..];
            if extra.trim().is_empty() {
                self.set_out(columns(extra));
            }
        }
        if let Some(row) = self.rows.last_mut() {
            row.language = word.trim().into();
            row.lines = lines.start - self.base..lines.end - self.base;
        }
    }

    /// Takes up to `by` spaces off each line of the last row, a block of code.
    fn set_out(&mut self, by: usize) {
        let Some(row) = self.rows.last_mut().filter(|_| by > 0) else {
            return;
        };
        let rich = std::mem::take(&mut row.rich);
        for (index, piece) in row.pieces.iter_mut().enumerate() {
            if index > 0 {
                row.rich.push("\n", &Style::default());
            }
            let line = &rich.text()[piece.shown.clone()];
            let indent = if line.starts_with('\t') {
                1
            } else {
                line.bytes().take_while(|b| *b == b' ').count().min(by)
            };
            let from = row.rich.len();
            row.rich.push(&line[indent..], &Style::default());
            piece.shown = from..row.rich.len();
            piece.source += indent;
        }
    }

    /// The cells of a table, a row each, line after line.
    fn table(&mut self, levels: &[Level], place: Range<usize>) {
        let mut levels = levels.to_vec();
        let mut lines = Vec::new();
        let mut at = place.start;
        for (index, line) in self.source[place.clone()].split('\n').enumerate() {
            let own = if index == 0 { 0 } else { inset(line, &levels) };
            lines.push((at + own, &line[own..]));
            at += line.len() + 1;
        }
        let mut columns = if lines.len() > 1 {
            table::columns(lines.remove(1).1)
        } else {
            Vec::new()
        };
        let cells: Vec<_> = lines.iter().map(|(_, line)| table::cells(line)).collect();
        let most = cells
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .max(columns.len());
        columns.resize(most, crate::row::Align::None);
        let grid = Arc::new(Grid {
            columns,
            lines: lines.len(),
            ragged: cells.iter().any(|cells| cells.len() < most),
        });
        let first = self.rows.len();
        for (index, ((start, line), cells)) in lines.iter().zip(&cells).enumerate() {
            for column in 0..most {
                let end = start + line.trim_end().len();
                let cell = cells
                    .get(column)
                    .map_or(end..end, |cell| cell.start + start..cell.end + start);
                let at = cell.start - self.base;
                let (rich, pieces) = words::alone(&self.source[cell.clone()], at, true, self.links);
                self.rows.push(Row {
                    kind: Kind::Cell {
                        line: index,
                        column,
                    },
                    levels: levels.clone(),
                    rich,
                    grid: Some(grid.clone()),
                    lines: at..cell.end - self.base,
                    inline: at..cell.end - self.base,
                    pieces,
                    ..Row::blank(0)
                });
                later_lines(&mut levels);
            }
        }
        // the first and the last one have the table's edges
        if let Some(row) = self.rows.get_mut(first) {
            row.lines.start = line_start(self.source, place.start) - self.base;
        }
        if let Some(row) = self.rows.last_mut() {
            row.lines.end = place.end - self.base;
        }
    }

    fn item(&mut self, item: &Node, loose: bool, mut levels: Vec<Level>) {
        let text = &self.source[item.range.clone()];
        let mut start = item.range.start + text.len() - text.trim_start().len();
        let first_line = line_start(self.source, start);
        let line = &self.source[first_line..line_end(self.source, start)];
        if line.contains('\t') {
            // the parser is not sure where it is after a tab
            let before = marks_before(line, &levels);
            let own = line[before..].trim_start();
            if own.starts_with(|c: char| c.is_ascii_digit() || "-*+".contains(c)) {
                start = first_line + line.len() - own.len();
            }
        }
        // how far the marker itself is set in, more than its list needs
        let own = first_line + inset(&self.source[first_line..start], &levels);
        let lead = &self.source[own..start];
        let lead = if lead.trim().is_empty() {
            columns(&self.source[first_line..start]) - columns(&self.source[first_line..own])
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
        let words = start + line.len() - after.trim_start_matches([' ', '\t']).len();
        let before = &self.source[first_line..words];
        let spaces = columns(before) - columns(before.trim_end_matches([' ', '\t']));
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
            label: None,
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
        let first = self.rows.len();
        if nothing && below {
            self.empty(Kind::Paragraph, &levels, start + line.len());
            later_lines(&mut levels);
        }
        self.inside(children, &levels);
        self.starts_at(first, start);
    }

    /// What `row` is in starts at `start`: its words can be on the line under
    /// the marker, which is still a part of it.
    fn starts_at(&mut self, row: usize, start: usize) {
        let line = line_start(self.source, start) - self.base;
        if let Some(row) = self.rows.get_mut(row) {
            row.lines.start = row.lines.start.min(line);
        }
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

    /// A row for each of the `lines` of a paragraph (see [`own_lines`]).
    fn each_line(
        &mut self,
        levels: &[Level],
        start: usize,
        words: &Words,
        lines: Vec<(Rich, Range<usize>, Range<usize>)>,
    ) {
        let mut levels = levels.to_vec();
        for (index, (mut rich, shown, place)) in lines.into_iter().enumerate() {
            let from = words
                .pieces
                .partition_point(|piece| piece.shown.start < shown.start);
            let mut pieces: Vec<_> = words.pieces[from..]
                .iter()
                .take_while(|piece| piece.shown.end <= shown.end)
                .map(|piece| Piece {
                    shown: piece.shown.start - shown.start..piece.shown.end - shown.start,
                    source: piece.source,
                })
                .collect();
            // spaces that end a line, a word about to be typed after them
            let line = line_end(self.source, place.end);
            let spaces = &self.source[place.end..line];
            let end = if spaces.is_empty() || !spaces.trim_matches([' ', '\t']).is_empty() {
                place.end
            } else {
                let from = rich.len();
                if !rich.text().ends_with(spaces) {
                    rich.push(spaces, &Style::default());
                    pieces.push(Piece {
                        shown: from..rich.len(),
                        source: place.end - self.base,
                    });
                }
                line
            };
            let first = if index == 0 { start } else { place.start };
            self.rows.push(Row {
                kind: Kind::Paragraph,
                levels: levels.clone(),
                rich,
                lines: line_start(self.source, first) - self.base..end - self.base,
                inline: place.start - self.base..end - self.base,
                pieces,
                ..Row::blank(0)
            });
            later_lines(&mut levels);
        }
    }

    /// A row with no words, its text to come at `at`.
    fn empty(&mut self, kind: Kind, levels: &[Level], at: usize) {
        self.rows.push(Row {
            kind,
            levels: levels.to_vec(),
            lines: line_start(self.source, at) - self.base..at - self.base,
            inline: at - self.base..at - self.base,
            ..Row::blank(0)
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
        for (index, line) in self.source[place.clone()].split('\n').enumerate() {
            let skip = if index == 0 { 0 } else { inset(line, levels) };
            if index > 0 {
                rich.push("\n", &style);
            }
            let from = rich.len();
            let own = &line[skip..];
            rich.push(own.strip_suffix('\r').unwrap_or(own), &style);
            pieces.push(Piece {
                shown: from..rich.len(),
                source: at + skip - self.base,
            });
            at += line.len() + 1;
        }
        self.rows.push(Row {
            kind,
            levels: levels.to_vec(),
            rich,
            lines: line_start(self.source, place.start) - self.base..place.end - self.base,
            inline: place.start - self.base..place.end - self.base,
            pieces,
            ..Row::blank(0)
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
        let mut words = Words::new(self.source, start..end, self.base);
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
        if kind == Kind::Paragraph
            && self.source[start..end].contains('\n')
            && !matches!(levels.last(), Some(Level::Item(_)))
        {
            words.rich = addresses(&words.rich);
            let lines = own_lines(self.source, start..end, levels, &words.rich, self.links);
            return self.each_line(levels, place.start, &words, lines);
        }
        words.rich = addresses(&words.rich);
        self.rows.push(Row {
            kind,
            levels: levels.to_vec(),
            rich: words.rich,
            lines: line_start(self.source, place.start) - self.base..place.end.max(end) - self.base,
            inline: start - self.base..end - self.base,
            pieces: words.pieces,
            ..Row::blank(0)
        });
    }
}

/// The lines of a paragraph that are rows of their own, one or more of its
/// source's each: what of `whole` each says, and where it is. Those that a mark
/// goes on through stay together, and so do those parted in another way than
/// by the line break.
fn own_lines(
    source: &str,
    place: Range<usize>,
    levels: &[Level],
    whole: &Rich,
    links: &Links,
) -> Vec<(Rich, Range<usize>, Range<usize>)> {
    /// Lines looked at together before the rest is taken as one row.
    const TOGETHER: usize = 12;
    let mut each = Vec::new();
    let mut at = place.start;
    for (index, line) in source[place].split('\n').enumerate() {
        let inset = if index == 0 { 0 } else { inset(line, levels) };
        let end = line.trim_end_matches([' ', '\t', '\r']).len().max(inset);
        let words = line[inset..end].trim_start_matches([' ', '\t']).len();
        each.push(at + end - words..at + end);
        at += line.len() + 1;
    }
    // the same lines as they are shown, in one go: there can be thousands
    let mut said = vec![Rich::default()];
    for (range, style) in whole.stretches() {
        for (index, part) in whole.text()[range].split('\n').enumerate() {
            if index > 0 {
                said.push(Rich::default());
            }
            if let Some(last) = said.last_mut() {
                last.push(part, style);
            }
        }
    }
    let plain = Style::default();
    let mut out = Vec::new();
    let (mut shown, mut from, mut row) = (0, 0, 0);
    while from < each.len() {
        let text = &source[each[from].clone()];
        let own = said.get(row).filter(|own| {
            own.text() == text && own.runs().iter().all(|(_, style)| *style == plain)
                || words::alone(text, 0, false, links).0 == **own
        });
        if let Some(own) = own.filter(|_| from + 1 < each.len() || row + 1 == said.len()) {
            let end = shown + own.len();
            out.push((own.clone(), shown..end, each[from].clone()));
            (shown, from, row) = (end + 1, from + 1, row + 1);
            continue;
        }
        let mut text = text.to_owned();
        let mut found = None;
        for (to, line) in each.iter().enumerate().skip(from + 1).take(TOGETHER) {
            text.push('\n');
            text.push_str(&source[line.clone()]);
            let (rich, _) = words::alone(&text, 0, false, links);
            let end = shown + rich.len();
            if whole.text().get(shown..end) == Some(rich.text())
                && whole.text()[end..].starts_with('\n')
                && whole.slice(shown..end) == rich
            {
                found = Some((to, end));
                break;
            }
        }
        let (to, end) = found.unwrap_or((each.len() - 1, whole.len()));
        row += 1 + whole.text()[shown..end].matches('\n').count();
        out.push((
            whole.slice(shown..end),
            shown..end,
            each[from].start..each[to].end,
        ));
        (shown, from) = (end + 1, to + 1);
    }
    out
}

/// How wide `text` is at the start of a line: a tab goes on to the next
/// fourth column.
pub(crate) fn columns(text: &str) -> usize {
    text.chars().fold(0, |at, sign| match sign {
        '\t' => at + 4 - at % 4,
        _ => at + 1,
    })
}

/// How much of a later line of a block belongs to what it is in.
pub(crate) fn inset(line: &str, levels: &[Level]) -> usize {
    let mut at = 0;
    // what a tab was wider than needed
    let mut spare = 0;
    for level in levels {
        let blank = line[at..].len() - line[at..].trim_start_matches([' ', '\t']).len();
        match level {
            Level::Quote | Level::Callout(_) if line[at + blank..].starts_with('>') => {
                at += blank + 1;
                spare = 0;
                if line[at..].starts_with(' ') {
                    at += 1;
                }
            }
            Level::Quote | Level::Callout(_) | Level::Fold(_) => {}
            Level::Item(item) => {
                let to = columns(&line[..at]) + item.width.saturating_sub(spare);
                spare = spare.saturating_sub(item.width);
                while columns(&line[..at]) < to && line[at..].starts_with([' ', '\t']) {
                    at += 1;
                    spare += columns(&line[..at]).saturating_sub(to);
                }
            }
        }
    }
    at
}
