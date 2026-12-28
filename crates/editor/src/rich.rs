// SPDX-License-Identifier: AGPL-3.0-or-later

//! Styled text: the words of one row of a note, without any Markdown marks.

use std::ops::Range;
use std::sync::Arc;

/// Where a link leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The address as the note has it.
    pub url: String,
    /// The title some links carry, empty for most.
    pub title: String,
    /// A web address written bare: it is a link by itself, with no marks.
    pub bare: bool,
}

/// Something in the text that is one sign to the caret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Atom {
    /// Its Markdown.
    pub written: String,
    /// What it is.
    pub object: Object,
}

/// What an [`Atom`] is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Object {
    /// `[[Note#Heading|label]]`
    Note {
        /// The title of the note it leads to.
        title: String,
        /// The heading in it, empty for none.
        heading: String,
        /// What it is shown as, empty for the title.
        label: String,
    },
    /// `[^1]`, with its label.
    Footnote(String),
    /// `![alt](address){width=320}`
    Image(Image),
}

/// A picture in the text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Image {
    /// Said in its place.
    pub alt: String,
    /// Where the file is.
    pub url: String,
    /// The title it carries, empty for most.
    pub title: String,
    /// How wide it is shown, its own width when `None`.
    pub width: Option<u32>,
    /// How high, when it does not follow from the width.
    pub height: Option<u32>,
    /// Where it stands.
    pub wrap: Wrap,
    /// Tenths of a percent cut from its top, right, bottom and left.
    pub crop: [u16; 4],
    /// What else its braces hold, kept as it is.
    pub others: String,
}

/// Where a picture stands in the text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Wrap {
    /// In its line, as a letter.
    #[default]
    Inline,
    /// On the left, the text beside it.
    Left,
    /// On the right, the text beside it.
    Right,
    /// Alone on its line, in the middle.
    Center,
    /// As wide as the text.
    Full,
}

/// The sign that stands for an [`Atom`] in the words.
pub const ATOM: char = '\u{fffc}';

impl Atom {
    /// What it says: read aloud, copied as text.
    #[must_use]
    pub fn said(&self) -> String {
        match &self.object {
            Object::Note { label, .. } if !label.is_empty() => label.clone(),
            Object::Note { title, heading, .. } if heading.is_empty() => title.clone(),
            Object::Note { title, heading, .. } => format!("{title} \u{203a} {heading}"),
            Object::Footnote(label) => format!("[{label}]"),
            Object::Image(_) => String::new(),
        }
    }
}

/// How a stretch of text looks.
#[expect(clippy::struct_excessive_bools, reason = "each is on or off by itself")]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Style {
    /// `**bold**`
    pub bold: bool,
    /// `*italic*`
    pub italic: bool,
    /// `~~strike~~`
    pub strike: bool,
    /// `` `code` ``
    pub code: bool,
    /// `[link](address)`
    pub link: Option<Arc<Link>>,
    /// `<u>underlined</u>`
    pub underline: bool,
    /// Markdown shown as written (maths, a tag).
    pub raw: bool,
    /// Each [`ATOM`] of the stretch is this.
    pub atom: Option<Arc<Atom>>,
}

/// The styles a command turns on and off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// Bold.
    Bold,
    /// Italic.
    Italic,
    /// Struck through.
    Strike,
    /// Inline code.
    Code,
    /// Underlined.
    Underline,
}

impl Style {
    /// Whether `mark` is on.
    #[must_use]
    pub fn has(&self, mark: Mark) -> bool {
        match mark {
            Mark::Bold => self.bold,
            Mark::Italic => self.italic,
            Mark::Strike => self.strike,
            Mark::Code => self.code,
            Mark::Underline => self.underline,
        }
    }

    /// Turns `mark` on or off.
    pub fn set(&mut self, mark: Mark, on: bool) {
        match mark {
            Mark::Bold => self.bold = on,
            Mark::Italic => self.italic = on,
            Mark::Strike => self.strike = on,
            Mark::Code => self.code = on,
            Mark::Underline => self.underline = on,
        }
    }
}

/// The marks that go around words.
pub(crate) const AROUND: [Mark; 4] = [Mark::Bold, Mark::Italic, Mark::Strike, Mark::Underline];

impl Style {
    /// Whether it has bold, italic, a line through or under.
    pub(crate) fn marked(&self) -> bool {
        AROUND.iter().any(|mark| self.has(*mark))
    }

    /// The same marks around words, and nothing else.
    pub(crate) fn marks(&self) -> Self {
        Self {
            bold: self.bold,
            italic: self.italic,
            strike: self.strike,
            underline: self.underline,
            ..Self::default()
        }
    }
}

/// Text with its styles. A line break inside a row is `\n`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rich {
    text: String,
    /// How many bytes each style covers, in order, neighbours different.
    runs: Vec<(usize, Style)>,
}

impl Rich {
    /// `text` in one style.
    #[must_use]
    pub fn new(text: impl Into<String>, style: Style) -> Self {
        let text = text.into();
        let runs = if text.is_empty() {
            Vec::new()
        } else {
            vec![(text.len(), style)]
        };
        Self { text, runs }
    }

    /// `text` with no style.
    #[must_use]
    pub fn plain(text: impl Into<String>) -> Self {
        Self::new(text, Style::default())
    }

    /// The words.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The styles and how many bytes each covers.
    #[must_use]
    pub fn runs(&self) -> &[(usize, Style)] {
        &self.runs
    }

    /// Length in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.text.len()
    }

    /// Whether there are no words.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Adds `text` in `style` at the end.
    pub fn push(&mut self, text: &str, style: &Style) {
        if text.is_empty() {
            return;
        }
        self.text.push_str(text);
        match self.runs.last_mut() {
            Some((len, last)) if last == style => *len += text.len(),
            _ => self.runs.push((text.len(), style.clone())),
        }
    }

    /// Adds `atom` at the end, as one sign.
    pub fn push_atom(&mut self, atom: Atom, style: &Style) {
        let style = Style {
            atom: Some(Arc::new(atom)),
            ..style.clone()
        };
        self.push(ATOM.encode_utf8(&mut [0; 4]), &style);
    }

    /// The words as they are read, what stands for something said.
    #[must_use]
    pub fn said(&self) -> String {
        let mut out = String::new();
        for (range, style) in self.stretches() {
            match &style.atom {
                Some(atom) => {
                    let count = self.text[range].chars().count();
                    out.push_str(&atom.said().repeat(count));
                }
                None => out.push_str(&self.text[range]),
            }
        }
        out
    }

    /// The words where nothing can stand for something: what does is spelled
    /// out as its Markdown.
    pub(crate) fn spelled(&self) -> String {
        let mut out = String::new();
        for (range, style) in self.stretches() {
            let words = &self.text[range];
            match &style.atom {
                Some(atom) => out.push_str(&atom.written.repeat(words.chars().count())),
                None => out.push_str(words),
            }
        }
        out
    }

    /// Adds `other` at the end.
    pub fn append(&mut self, other: &Self) {
        for (range, style) in other.stretches() {
            self.push(&other.text[range], style);
        }
    }

    /// Each stretch of one style, with where it is.
    pub fn stretches(&self) -> impl Iterator<Item = (Range<usize>, &Style)> {
        let mut at = 0;
        self.runs.iter().map(move |(len, style)| {
            let range = at..at + len;
            at += len;
            (range, style)
        })
    }

    /// The part in `range`.
    #[must_use]
    pub fn slice(&self, range: Range<usize>) -> Self {
        let mut out = Self::default();
        for (run, style) in self.stretches() {
            let (from, to) = (run.start.max(range.start), run.end.min(range.end));
            if from < to {
                out.push(&self.text[from..to], style);
            }
        }
        out
    }

    /// The same with `range` replaced by `with`.
    #[must_use]
    pub fn replaced(&self, range: Range<usize>, with: &Self) -> Self {
        let mut out = self.slice(0..range.start);
        out.append(with);
        out.append(&self.slice(range.end..self.len()));
        out
    }

    /// The same with `change` made to every style in `range`.
    #[must_use]
    pub fn restyled(&self, range: Range<usize>, change: impl Fn(&mut Style)) -> Self {
        let mut middle = Self::default();
        let part = self.slice(range.clone());
        for (run, style) in part.stretches() {
            let mut style = style.clone();
            change(&mut style);
            middle.push(&part.text[run], &style);
        }
        self.replaced(range, &middle)
    }

    /// The style of the character ending at `at`, or of the first one.
    #[must_use]
    pub fn style_before(&self, at: usize) -> Style {
        self.stretches()
            .find(|(run, _)| run.contains(&at.saturating_sub(1)))
            .map_or_else(Style::default, |(_, style)| style.clone())
    }

    /// The style of the character starting at `at`.
    #[must_use]
    pub fn style_after(&self, at: usize) -> Style {
        self.stretches()
            .find(|(run, _)| run.contains(&at))
            .map_or_else(Style::default, |(_, style)| style.clone())
    }

    /// The same as Markdown can hold it: no spaces at the start of a line
    /// or before a line break, no empty line, none in bold, italic or struck at the edges.
    #[must_use]
    pub fn settled(&self) -> Self {
        self.settled_at(0).0
    }

    /// [`Self::settled`], and where the place `at` has gone.
    #[must_use]
    pub fn settled_at(&self, at: usize) -> (Self, usize) {
        let mut keep = Self::default();
        let mut place = 0;
        let mut start = 0;
        for line in self.text.split_inclusive('\n') {
            let ended = line.ends_with('\n');
            let words = line.trim_start_matches([' ', '\t']);
            let from = start + line.len() - words.len();
            let to = if ended {
                from + words.trim_end_matches([' ', '\t', '\r', '\n']).len()
            } else {
                from + words.len()
            };
            if at >= start {
                place = keep.len() + at.clamp(from, to) - from;
            }
            keep.append(&self.slice(from..to));
            start += line.len();
            // an empty line in the middle would part the row in two
            let doubled = keep.is_empty() || keep.text.ends_with('\n');
            if ended && !doubled {
                keep.push("\n", &self.style_after(start - 1));
                if at >= start {
                    place = keep.len();
                }
            }
        }
        for mark in AROUND {
            for range in keep.ranges(|style| style.has(mark)) {
                let text = &keep.text[range.clone()];
                let start = range.start + text.len() - text.trim_start().len();
                let end = range.start + text.trim_end().len();
                let plain = |style: &mut Style| style.set(mark, false);
                if start >= end {
                    keep = keep.restyled(range, plain);
                } else {
                    keep = keep.restyled(range.start..start, plain);
                    keep = keep.restyled(end..range.end, plain);
                }
            }
        }
        // they lead somewhere already
        let leads = |style: &Style| {
            let object = style.atom.as_ref().map(|atom| &atom.object);
            matches!(object, Some(Object::Note { .. } | Object::Footnote(_)))
        };
        for range in keep.ranges(|style| style.link.is_some() && leads(style)) {
            keep = keep.restyled(range, |style| style.link = None);
        }
        (keep, place)
    }

    /// Whether both read the same. An address that is a link by itself is
    /// the same with marks around it or not.
    #[must_use]
    pub fn reads_as(&self, other: &Self) -> bool {
        self.without_addresses() == other.without_addresses()
    }

    /// The same without the links that only repeat their address.
    #[must_use]
    pub(crate) fn without_addresses(&self) -> Self {
        let mut out = self.clone();
        for range in self.ranges(|style| style.link.is_some()) {
            let style = self.style_after(range.start);
            let text = &self.text[range.clone()];
            let itself = style.link.is_some_and(|link| {
                link.bare
                    || link.title.is_empty()
                        && link.url == text
                        && text.starts_with("http")
                        && text.contains("://")
            });
            if itself {
                out = out.restyled(range, |style| style.link = None);
            }
        }
        out
    }

    /// How far both are the same.
    pub(crate) fn shared(&self, other: &Self) -> usize {
        let same = self
            .text
            .bytes()
            .zip(other.text.bytes())
            .take_while(|(a, b)| a == b);
        let mut at = same.count();
        while !self.text.is_char_boundary(at) || !other.text.is_char_boundary(at) {
            at -= 1;
        }
        let mut from = 0;
        for (range, style) in self.stretches() {
            let end = range.end.min(at);
            if from >= end
                || other.slice(from..end) != Self::new(&self.text[from..end], style.clone())
            {
                break;
            }
            from = end;
        }
        from
    }

    /// The same with a space for each line break.
    pub(crate) fn on_one_line(&self) -> Self {
        self.with('\n', " ")
    }

    /// The same with `with` for each `sign`.
    pub(crate) fn with(&self, sign: char, with: &str) -> Self {
        let mut out = Self::default();
        for (range, style) in self.stretches() {
            out.push(&self.text[range].replace(sign, with), style);
        }
        out
    }

    /// The longest stretches where `wanted` holds.
    pub(crate) fn ranges(&self, wanted: impl Fn(&Style) -> bool) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        for (range, _) in self.stretches().filter(|(_, style)| wanted(style)) {
            match out.last_mut() {
                Some(last) if last.end == range.start => last.end = range.end,
                _ => out.push(range),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bold() -> Style {
        Style {
            bold: true,
            ..Style::default()
        }
    }

    #[test]
    fn neighbours_of_one_style_join() {
        let mut rich = Rich::plain("a");
        rich.push("b", &Style::default());
        rich.push("c", &bold());
        assert_eq!(rich.runs().len(), 2);
        assert_eq!(rich.replaced(2..3, &Rich::plain("d")).runs().len(), 1);
    }

    #[test]
    fn spaces_leave_the_edges_of_bold() {
        let rich = Rich::new(" two words ", bold()).settled();
        assert_eq!(rich.text(), "two words ");
        assert_eq!(rich.runs(), [(9, bold()), (1, Style::default())]);
        assert_eq!(Rich::plain("a  \n  b ").settled().text(), "a\nb ");
    }
}
