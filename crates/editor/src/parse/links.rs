// SPDX-License-Identifier: AGPL-3.0-or-later

//! What in a note leads to something far from it: links whose address is
//! defined apart, and the marks of footnotes.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use pulldown_cmark::Parser;

use super::fold::folds;
use super::{OPTIONS, line_start, readable};

/// Each footnote's mark in `source`, those that start its text left out.
fn footnotes(source: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    source.match_indices("[^").filter_map(move |(at, _)| {
        let len = source[at..].find([']', '\n'])?;
        let end = at + len + 1;
        let before = &source[line_start(source, at)..at];
        let text = source[end..].starts_with(':')
            && before
                .chars()
                .all(|c| c.is_ascii_digit() || " \t>-+*.)".contains(c));
        (source[at + len..].starts_with(']') && !text).then_some(at..end)
    })
}

/// `source` with braces for the brackets of its footnotes' marks. They are
/// looked for apart, and the parser would take a link around one for text or
/// not after what is far from it in the note. A `\r` alone is a space: only
/// the parser would end a line there.
pub(super) fn unmarked(source: &str) -> Cow<'_, str> {
    let mut out = Cow::Borrowed(source);
    for (at, _) in source.match_indices('\r') {
        if !source[at + 1..].starts_with('\n') {
            out.to_mut().replace_range(at..=at, " ");
        }
    }
    for mark in footnotes(source) {
        let text = out.to_mut();
        text.replace_range(mark.start..=mark.start, "{");
        text.replace_range(mark.end - 1..mark.end, "}");
    }
    out
}

/// `text`, that comes from `source`, with its footnotes' marks back.
pub(super) fn remarked(text: &str, source: &str) -> String {
    let mut out = text.to_owned();
    for mark in footnotes(source) {
        let label = &source[mark.start + 1..mark.end - 1];
        out = out.replacen(&format!("{{{label}}}"), &source[mark.clone()], 1);
    }
    out
}

/// The addresses of links defined apart in a note (`[name]: address`), so that
/// a part of it can be read alone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Links {
    /// The address and the title of each name.
    pub(super) known: HashMap<String, (String, String)>,
    /// Two parts of the note define the same one: each goes by its own.
    pub doubled: bool,
}

impl Links {
    /// Those defined in `source`.
    pub fn of(source: &str) -> Self {
        let mut links = Self::default();
        if Self::any(source) {
            links.add(source);
        }
        links
    }

    /// Whether there may be one, not only the text of footnotes.
    pub fn any(source: &str) -> bool {
        source.match_indices("]:").any(|(at, _)| {
            let open = source[..at].rfind('[');
            open.is_some_and(|open| !source[open..].starts_with("[^"))
        })
    }

    fn add(&mut self, source: &str) {
        let mut end = 0;
        for fold in folds(source) {
            self.add_stretch(&source[end..fold.range.start]);
            self.add(&source[fold.body]);
            end = fold.range.end;
        }
        self.add_stretch(&source[end..]);
    }

    fn add_stretch(&mut self, source: &str) {
        let (source, _) = readable(source);
        let parser = Parser::new_ext(&source, OPTIONS);
        for (name, link) in parser.reference_definitions().iter() {
            let title = link.title.as_deref().unwrap_or_default();
            let link = (link.dest.to_string(), title.to_owned());
            self.doubled |= self.known.insert(named(name), link).is_some();
        }
    }

    /// Whether these are among `others`, with the same addresses.
    pub fn within(&self, others: &Self) -> bool {
        self.known
            .iter()
            .all(|(name, link)| others.known.get(name) == Some(link))
    }
}

/// A link's name as others can write it too.
pub(super) fn named(name: &str) -> String {
    let words: Vec<_> = name.split_whitespace().collect();
    words.join(" ").to_lowercase()
}
