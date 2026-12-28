// SPDX-License-Identifier: AGPL-3.0-or-later

//! The words of a row: their marks left out, their places in the source kept.

use std::ops::Range;
use std::sync::Arc;

use pulldown_cmark::{Event, Tag};

use super::links::{remarked, unmarked};
use super::{Links, Node, tree};
use crate::emoji::emoji;
use crate::rich::{Atom, Image, Link, Object, Rich, Style, Wrap};
use crate::row::Piece;

/// What Markdown knows nothing of, found in the source beforehand.
enum Found {
    Atom(Atom),
    Emoji(&'static str),
}

pub(super) struct Words<'a> {
    source: &'a str,
    /// What is added to a place in `source` for one in the block.
    shift: isize,
    pub rich: Rich,
    pub pieces: Vec<Piece>,
    /// What was found, the first one last.
    found: Vec<(Range<usize>, Found)>,
    /// The source up to here is read.
    done: usize,
    /// In a cell, where a bar is escaped even in code.
    cell: bool,
}

impl<'a> Words<'a> {
    /// Reads what is in `range` of `source`, whose block starts at `base`.
    pub fn new(source: &'a str, range: Range<usize>, base: usize) -> Self {
        Self {
            source,
            shift: -base.cast_signed(),
            rich: Rich::default(),
            pieces: Vec::new(),
            found: found(source, range),
            done: 0,
            cell: false,
        }
    }

    pub fn nodes(&mut self, nodes: &[Node], style: &Style, open: bool) {
        let mut at = 0;
        while let Some(node) = nodes.get(at) {
            at += 1;
            if let Event::InlineHtml(tag) | Event::Html(tag) = &node.event
                && let Some((name, mark)) = tag_style(tag)
                && let Some(count) = closing(&nodes[at..], name)
            {
                let mut style = style.clone();
                mark(&mut style);
                self.nodes(&nodes[at..at + count], &style, false);
                at += count + 1;
                continue;
            }
            self.node(node, style, open);
        }
    }

    /// `open`: no mark is open around it.
    fn node(&mut self, node: &Node, style: &Style, open: bool) {
        if node.range.end <= self.done && !node.range.is_empty() {
            return;
        }
        let mut style = style.clone();
        match &node.event {
            Event::Text(text) if same(text, &self.source[node.range.clone()]) => {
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
                let own = &self.source[node.range.clone()];
                style.link = Some(Arc::new(Link {
                    url: remarked(dest_url, own),
                    title: remarked(title, own),
                    bare: false,
                }));
                self.nodes(&node.children, &style, false);
            }
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => self.image(node, dest_url, title, &style),
            Event::Code(code) => {
                style.code = true;
                let code = remarked(code, &self.source[node.range.clone()]);
                if self.cell {
                    self.rich.push(&code.replace("\\|", "|"), &style);
                } else {
                    self.rich.push(&code, &style);
                }
            }
            Event::SoftBreak | Event::HardBreak => self.rich.push("\n", &style),
            Event::InlineHtml(tag) if is_break(tag) => self.rich.push("\n", &style),
            Event::TaskListMarker(_) => {}
            Event::FootnoteReference(_) => {
                self.plain(node.range.start, node.range.end, &style, open);
            }
            // maths, a tag
            _ => {
                style.raw = true;
                for (index, line) in self.source[node.range.clone()].split('\n').enumerate() {
                    if index > 0 {
                        self.rich.push("\n", &style);
                    }
                    let line = line.trim_end_matches('\r');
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

    /// The same words in the note and on screen, but for what was found in
    /// them.
    pub fn plain(&mut self, from: usize, to: usize, style: &Style, open: bool) {
        let mut from = from.max(self.done);
        while from < to {
            while self
                .found
                .last()
                .is_some_and(|(range, _)| range.start < from)
            {
                self.found.pop();
            }
            let Some((range, found)) = self.found.pop_if(|(range, _)| range.start < to) else {
                break;
            };
            self.same(from, range.start, style, open);
            match found {
                Found::Atom(atom) => self.rich.push_atom(atom, style),
                Found::Emoji(sign) => self.rich.push(sign, style),
            }
            self.done = range.end;
            from = range.end;
        }
        self.same(from, to, style, open);
    }

    fn same(&mut self, from: usize, to: usize, style: &Style, open: bool) {
        if from >= to {
            return;
        }
        let shown = self.rich.len();
        self.rich.push(&self.source[from..to], style);
        if !open {
            return;
        }
        let source = from.wrapping_add_signed(self.shift);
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

    /// A picture, with the braces some have right after them.
    fn image(&mut self, node: &Node, url: &str, title: &str, style: &Style) {
        let own = &self.source[node.range.clone()];
        let mut image = Image {
            alt: remarked(&said(&node.children), own),
            url: remarked(url, own),
            title: remarked(title, own),
            ..Image::default()
        };
        let mut end = node.range.end;
        if let Some(braces) = self.source[end..].strip_prefix('{')
            && let Some(len) = braces.find(['}', '\n'])
            && braces[len..].starts_with('}')
            && !braces[..len].trim().is_empty()
        {
            image.set(&braces[..len]);
            end += len + 2;
        }
        let mut written = self.source[node.range.start..end].to_owned();
        if self.cell {
            written = written.replace("\\|", "|");
        }
        let object = Object::Image(image);
        self.rich.push_atom(Atom { written, object }, style);
        self.done = end;
    }
}

/// Whether the parser gives `text` as it is in the note, `source`. A name such
/// as `&nGg;` can come out as long as it was.
fn same(text: &str, source: &str) -> bool {
    text == source || text.len() == source.len() && !source.starts_with('&')
}

/// The words in a picture's brackets.
fn said(nodes: &[Node]) -> String {
    let mut out = String::new();
    for node in nodes {
        match &node.event {
            Event::Text(text) | Event::Code(text) => out.push_str(text),
            Event::SoftBreak | Event::HardBreak => out.push(' '),
            _ => out.push_str(&said(&node.children)),
        }
    }
    out
}

impl Image {
    /// Takes in what its braces say.
    fn set(&mut self, braces: &str) {
        for part in braces.split_whitespace() {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            let value = value.trim_matches('"');
            let size = || {
                value
                    .trim_end_matches("px")
                    .parse::<f32>()
                    .ok()
                    .filter(|size| (0.5..100_000.).contains(size))
            };
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "checked to be a size"
            )]
            let known = match key {
                "width" => size().map(|size| self.width = Some(size.round() as u32)),
                "height" => size().map(|size| self.height = Some(size.round() as u32)),
                "wrap" => wrap(value).map(|wrap| self.wrap = wrap),
                "crop" => crop(value).map(|crop| self.crop = crop),
                _ => None,
            };
            if known.is_none() {
                if !self.others.is_empty() {
                    self.others.push(' ');
                }
                self.others.push_str(part);
            }
        }
    }

    /// Its Markdown.
    #[must_use]
    pub fn write(&self) -> String {
        let alt = self.alt.replace('\\', "\\\\").replace('[', "\\[");
        let alt = alt.replace(']', "\\]");
        let mut out = format!("![{alt}](");
        crate::write::address(&mut out, &self.url, &self.title);
        out.push(')');
        let mut keys = Vec::new();
        keys.extend(self.width.map(|width| format!("width={width}")));
        keys.extend(self.height.map(|height| format!("height={height}")));
        let wrap = match self.wrap {
            Wrap::Inline => None,
            Wrap::Left => Some("left"),
            Wrap::Right => Some("right"),
            Wrap::Center => Some("center"),
            Wrap::Full => Some("full"),
        };
        keys.extend(wrap.map(|wrap| format!("wrap={wrap}")));
        if self.crop != [0; 4] {
            let sides = self.crop.map(|side| {
                let (whole, tenth) = (side / 10, side % 10);
                if tenth == 0 {
                    whole.to_string()
                } else {
                    format!("{whole}.{tenth}")
                }
            });
            keys.push(format!("crop={}", sides.join(",")));
        }
        if !self.others.is_empty() {
            keys.push(self.others.clone());
        }
        if !keys.is_empty() {
            out.push('{');
            out.push_str(&keys.join(" "));
            out.push('}');
        }
        out
    }
}

fn wrap(value: &str) -> Option<Wrap> {
    Some(match value {
        "inline" => Wrap::Inline,
        "left" => Wrap::Left,
        "right" => Wrap::Right,
        "center" => Wrap::Center,
        "full" => Wrap::Full,
        _ => return None,
    })
}

fn crop(value: &str) -> Option<[u16; 4]> {
    let mut sides = [0; 4];
    let mut parts = value.split(',');
    for side in &mut sides {
        let part: f32 = parts.next()?.trim().parse().ok()?;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "checked to be a part of a whole"
        )]
        if (0. ..100.).contains(&part) {
            *side = (part * 10.).round() as u16;
        } else {
            return None;
        }
    }
    let [top, right, bottom, left] = sides;
    (parts.next().is_none() && top + bottom < 1000 && left + right < 1000).then_some(sides)
}

fn is_break(tag: &str) -> bool {
    let name = tag.trim_start_matches('<').trim_end_matches(['>', '/']);
    name.trim().eq_ignore_ascii_case("br")
}

type Change = fn(&mut Style);

/// The style a tag gives to what is inside it.
fn tag_style(tag: &str) -> Option<(&'static str, Change)> {
    let name = tag.strip_prefix('<')?.strip_suffix('>')?;
    let marks: [(&str, Change); 8] = [
        ("u", |style| style.underline = true),
        ("b", |style| style.bold = true),
        ("strong", |style| style.bold = true),
        ("i", |style| style.italic = true),
        ("em", |style| style.italic = true),
        ("s", |style| style.strike = true),
        ("del", |style| style.strike = true),
        ("strike", |style| style.strike = true),
    ];
    marks
        .into_iter()
        .find(|(known, _)| name.eq_ignore_ascii_case(known))
}

/// How many of `nodes` come before the one that closes `name`.
fn closing(nodes: &[Node], name: &str) -> Option<usize> {
    let mut depth = 0;
    nodes.iter().position(|node| {
        let Event::InlineHtml(tag) = &node.event else {
            return false;
        };
        let own = |tag: &str| tag.eq_ignore_ascii_case(name);
        if tag
            .strip_prefix('<')
            .and_then(|t| t.strip_suffix('>'))
            .is_some_and(own)
        {
            depth += 1;
            return false;
        }
        let closes = tag
            .strip_prefix("</")
            .and_then(|tag| tag.strip_suffix('>'))
            .is_some_and(|tag| own(tag.trim_end()));
        if closes && depth > 0 {
            depth -= 1;
            return false;
        }
        closes
    })
}

/// The links to notes, footnotes and names of emoji in `range`, the first
/// one last.
fn found(source: &str, range: Range<usize>) -> Vec<(Range<usize>, Found)> {
    let text = &source[range.clone()];
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(next) = text[at..].find(['\\', '`', '[', ':', '$']) {
        at += next;
        let rest = &text[at..];
        let len = match rest.as_bytes()[0] {
            b'\\' => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
            b'`' => {
                let fence = rest.len() - rest.trim_start_matches('`').len();
                code_end(&rest[fence..], fence).map_or(fence, |end| fence + end)
            }
            // `$[[1]]$` is maths
            b'$' => math_end(rest).unwrap_or(1),
            b':' => {
                let name = rest[1..].find(':').map(|end| &rest[1..=end]);
                match name.and_then(|name| Some((name, emoji(name)?))) {
                    Some((name, sign)) => {
                        let len = name.len() + 2;
                        out.push((at..at + len, Found::Emoji(sign)));
                        len
                    }
                    None => 1,
                }
            }
            _ => match note(rest).or_else(|| footnote(rest)) {
                Some(atom) => {
                    let (atom, len) = atom;
                    out.push((at..at + len, Found::Atom(atom)));
                    len
                }
                None => 1,
            },
        };
        at += len;
    }
    for (place, _) in &mut out {
        *place = place.start + range.start..place.end + range.start;
    }
    out.reverse();
    out
}

/// Where code that `fence` backticks opened ends.
pub(super) fn code_end(text: &str, fence: usize) -> Option<usize> {
    let mut at = 0;
    while let Some(next) = text[at..].find('`') {
        at += next;
        let run = text[at..].len() - text[at..].trim_start_matches('`').len();
        at += run;
        if run == fence {
            return Some(at);
        }
    }
    None
}

fn math_end(text: &str) -> Option<usize> {
    let inside = text[1..].split(['$', '\n']).next()?;
    let end = 1 + inside.len();
    (text[end..].starts_with('$')
        && !inside.is_empty()
        && !inside.starts_with(char::is_whitespace)
        && !inside.ends_with(char::is_whitespace)
        && !text[end + 1..].starts_with(|c: char| c.is_ascii_digit()))
    .then_some(end + 1)
}

/// `[[Note#Heading|label]]` at the start of `text`.
fn note(text: &str) -> Option<(Atom, usize)> {
    let inside = text.strip_prefix("[[")?;
    let inside = &inside[..inside.find(']')?];
    let written = text.get(..inside.len() + 4)?;
    if !written.ends_with("]]") || inside.contains('\n') {
        return None;
    }
    let (target, label) = match inside.split_once('|') {
        // the sign is escaped in a table
        Some((target, label)) => (target.strip_suffix('\\').unwrap_or(target), Some(label)),
        None => (inside, None),
    };
    let (title, heading) = match target.split_once('#') {
        Some((title, heading)) => (title, Some(heading)),
        None => (target, None),
    };
    // one without a title is a heading of the note itself
    let named = !title.trim().is_empty() || heading.is_some() && title.is_empty();
    let empty = |part: Option<&str>| part.is_some_and(|part| part.trim().is_empty());
    if !named || empty(heading) || empty(label) || title.contains('[') {
        return None;
    }
    let part = |part: &str| part.trim().replace("\\|", "|");
    let atom = Atom {
        // the same in a table and out of it
        written: written.replace("\\|", "|"),
        object: Object::Note {
            title: part(title),
            heading: heading.map_or_default(part),
            label: label.map_or_default(part),
        },
    };
    Some((atom, written.len()))
}

/// `[^1]` at the start of `text`.
fn footnote(text: &str) -> Option<(Atom, usize)> {
    let inside = text.strip_prefix("[^")?;
    let label = &inside[..inside.find(']')?];
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
    (!label.is_empty() && label.chars().all(word)).then(|| {
        let atom = Atom {
            written: text[..label.len() + 3].to_owned(),
            object: Object::Footnote(label.to_owned()),
        };
        (atom, label.len() + 3)
    })
}

/// A part of the source that can hold words only, as a cell of a table: a `#`
/// or a `-` that starts it is text. It is at `at` in its block.
pub(super) fn alone(text: &str, at: usize, cell: bool, links: &Links) -> (Rich, Vec<Piece>) {
    // something before it, so that it starts no block
    const BEFORE: &str = "a ";
    let source = format!("{BEFORE}{text}");
    let read = unmarked(&source);
    let nodes = tree(&read, links);
    let mut words = Words::new(&source, BEFORE.len()..source.len(), 0);
    words.shift = at.cast_signed() - BEFORE.len().cast_signed();
    words.done = BEFORE.len();
    words.cell = cell;
    match nodes.as_slice() {
        [node] if node.tag() == Some(&Tag::Paragraph) => {
            words.nodes(&node.children, &Style::default(), true);
        }
        _ => {
            let style = Style {
                raw: true,
                ..Style::default()
            };
            words.same(BEFORE.len(), source.len(), &style, true);
        }
    }
    // spaces at its end, that the next word is about to come after
    let end = source.trim_end().len().max(BEFORE.len());
    words.plain(end, source.len(), &Style::default(), true);
    (addresses(&words.rich), words.pieces)
}

/// Web addresses written bare are links.
pub(super) fn addresses(rich: &Rich) -> Rich {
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
