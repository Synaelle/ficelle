// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rows back into Markdown. Only what an edit touches goes through here.
//! What is written is read again before it is used: the first way of writing
//! it that reads as what was meant is the one taken.

use crate::parse::blocks;
use crate::rich::{Link, Rich, Style};
use crate::row::{Kind, Level, Marker, Row};

/// How careful to be with signs that Markdown could take for marks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Escape {
    /// Written as they are.
    None,
    /// The ones that would start a heading, a list or a quote.
    Start,
    /// All of them.
    All,
}

/// Every way of writing a piece, the plainest first.
const WAYS: [(char, Escape); 6] = [
    ('*', Escape::None),
    ('*', Escape::Start),
    ('_', Escape::None),
    ('_', Escape::Start),
    ('*', Escape::All),
    ('_', Escape::All),
];

/// `middle` as Markdown between `before` and `after`, the parts of the row's
/// source that stay as they are, so that the row reads as `whole`. `None`
/// when no way of writing it does.
pub(crate) fn inline(
    before: &str,
    middle: &Rich,
    after: &str,
    whole: &Rich,
    kind: Kind,
) -> Option<String> {
    let middle = &middle.without_addresses();
    for (italic, escape) in WAYS {
        let starts = before.is_empty() || before.ends_with('\n');
        let written = marks(middle, italic, escape, starts);
        if reads(&format!("{before}{written}{after}"), whole, kind) {
            return Some(written);
        }
    }
    None
}

/// All the words of a row as Markdown.
pub(crate) fn words(whole: &Rich, kind: Kind) -> String {
    // an empty last line is not Markdown's to keep
    let whole = &whole.slice(0..whole.text().trim_end_matches('\n').len());
    if let Some(written) = inline("", whole, "", whole, kind) {
        return written;
    }
    // no marks can say it here (bold in the middle of a word, against a
    // sign), or a tag shown as written was broken: the words matter more
    // than their style
    let mut plain = whole.clone();
    for change in [
        (|style| style.raw = false) as fn(&mut Style),
        |style| {
            *style = Style {
                link: style.link.take(),
                ..Style::default()
            }
        },
        |style| *style = Style::default(),
    ] {
        plain = plain.restyled(0..plain.len(), change);
        if let Some(written) = inline("", &plain, "", &plain, kind) {
            return written;
        }
    }
    marks(&plain, '*', Escape::All, true)
}

/// Whether `source` alone is one row of `kind` that says `whole`.
fn reads(source: &str, whole: &Rich, kind: Kind) -> bool {
    let line = match kind {
        Kind::Heading(depth) => format!("{} {source}", "#".repeat(depth.into())),
        _ => source.to_owned(),
    };
    if whole.is_empty() {
        return source.is_empty();
    }
    match blocks(&line).as_slice() {
        [block] => matches!(block.rows.as_slice(),
            [row] if row.kind == kind && row.levels.is_empty() && row.rich.reads_as(whole)),
        _ => false,
    }
}

/// The marks a style needs around it, the outermost first.
#[derive(Clone, PartialEq, Eq)]
enum Open {
    Link(std::sync::Arc<Link>),
    Strike,
    Bold,
    Italic,
}

fn wanted(style: &Style) -> Vec<Open> {
    let mut open = Vec::new();
    if let Some(link) = style.link.as_ref().filter(|link| !link.bare) {
        open.push(Open::Link(link.clone()));
    }
    if style.strike {
        open.push(Open::Strike);
    }
    if style.bold {
        open.push(Open::Bold);
    }
    if style.italic {
        open.push(Open::Italic);
    }
    open
}

fn marks(rich: &Rich, italic: char, escape: Escape, starts: bool) -> String {
    let mut out = String::new();
    let mut open: Vec<Open> = Vec::new();
    let runs: Vec<_> = rich.stretches().collect();
    for (index, (range, style)) in runs.iter().enumerate() {
        let mut next = wanted(style);
        // the mark that goes on the longest is opened first, so that it need
        // not close and open again at the next one
        let lasts = |mark: &Open| {
            runs[index..]
                .iter()
                .take_while(|(_, style)| wanted(style).contains(mark))
                .count()
        };
        let kept = open.iter().take_while(|mark| next.contains(mark)).count();
        for mark in open.drain(kept..).rev() {
            close(&mut out, &mark, italic);
        }
        next.retain(|mark| !open.contains(mark));
        next.sort_by_key(|mark| std::cmp::Reverse(lasts(mark)));
        for mark in next {
            match mark {
                Open::Link(_) => out.push('['),
                Open::Strike => out.push_str("~~"),
                Open::Bold => out.push_str("**"),
                Open::Italic => out.push(italic),
            }
            open.push(mark);
        }
        let words = &rich.text()[range.clone()];
        if style.raw {
            out.push_str(words);
        } else if style.code {
            code(&mut out, words);
        } else {
            escaped(&mut out, words, escape, starts);
        }
    }
    for mark in open.iter().rev() {
        close(&mut out, mark, italic);
    }
    out
}

fn close(out: &mut String, mark: &Open, italic: char) {
    match mark {
        Open::Strike => out.push_str("~~"),
        Open::Bold => out.push_str("**"),
        Open::Italic => out.push(italic),
        Open::Link(link) => {
            out.push_str("](");
            let plain = !link.url.is_empty()
                && !link.url.contains([' ', '<', '>', '\n'])
                && link.url.matches('(').count() == link.url.matches(')').count();
            if plain {
                out.push_str(&link.url);
            } else {
                out.push('<');
                out.push_str(
                    &link
                        .url
                        .replace('<', "\\<")
                        .replace('>', "\\>")
                        .replace('\n', " "),
                );
                out.push('>');
            }
            if !link.title.is_empty() {
                out.push_str(" \"");
                out.push_str(&link.title.replace('\\', "\\\\").replace('"', "\\\""));
                out.push('"');
            }
            out.push(')');
        }
    }
}

/// Code between one more backtick than the longest run inside it.
fn code(out: &mut String, words: &str) {
    let mut longest = 0;
    let mut run = 0;
    for sign in words.chars() {
        run = if sign == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat(longest + 1);
    let room = words.starts_with('`')
        || words.ends_with('`')
        || words.starts_with(' ') && words.ends_with(' ') && !words.trim().is_empty();
    let space = if room { " " } else { "" };
    let words = words.replace('\n', " ");
    for part in [&fence, space, &words, space, &fence] {
        out.push_str(part);
    }
}

fn escaped(out: &mut String, words: &str, escape: Escape, starts: bool) {
    for (index, line) in words.split('\n').enumerate() {
        if index > 0 {
            // two spaces keep the line break in every Markdown app
            out.push_str("  \n");
        }
        let mut line = line;
        let at_start = if index > 0 {
            true
        } else {
            starts && out.is_empty()
        };
        if escape != Escape::None && at_start {
            let digits = line.bytes().take_while(u8::is_ascii_digit).count();
            let sign = line[digits..].chars().next();
            if matches!(sign, Some('.' | ')')) && digits > 0
                || matches!(sign, Some('#' | '-' | '+' | '>' | '=' | '*' | '|')) && digits == 0
            {
                out.push_str(&line[..digits]);
                out.push('\\');
                line = &line[digits..];
                let first = line.chars().next().map_or(0, char::len_utf8);
                out.push_str(&line[..first]);
                line = &line[first..];
            }
        }
        for sign in line.chars() {
            if escape == Escape::All
                && matches!(
                    sign,
                    '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '~' | '$' | '&'
                )
            {
                out.push('\\');
            }
            out.push(sign);
        }
    }
}

/// A row to write: what it is and its own Markdown, one entry a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Draft {
    pub kind: Kind,
    pub levels: Vec<Level>,
    pub lines: Vec<String>,
}

impl Draft {
    /// `row` as it is in `source`, its block's text.
    pub fn of(row: &Row, source: &str) -> Self {
        let lines = source[row.inline.clone()]
            .split('\n')
            .enumerate()
            .map(|(index, line)| {
                let line = if index == 0 {
                    line
                } else {
                    &line[crate::parse::inset(line, &row.levels)..]
                };
                match row.kind {
                    Kind::Block => line.to_owned(),
                    _ if index > 0 => line.trim_start().to_owned(),
                    _ => line.to_owned(),
                }
            })
            .collect();
        Self {
            kind: row.kind,
            levels: row.levels.clone(),
            lines,
        }
    }

    /// Whether it has nothing to show.
    pub fn blank(&self) -> bool {
        self.levels.is_empty()
            && self.kind == Kind::Paragraph
            && self.lines.iter().all(|line| line.trim().is_empty())
    }

    pub fn write(&self) -> String {
        let mut first = String::new();
        for level in &self.levels {
            match level {
                Level::Quote => first.push_str("> "),
                Level::Item(item) if item.first => {
                    let marker = item.marker.write();
                    first.push_str(&" ".repeat(item.lead));
                    first.push_str(&marker);
                    first.push_str(&" ".repeat(item.width - item.lead - marker.len()));
                    match item.task {
                        Some(true) => first.push_str("[x] "),
                        Some(false) => first.push_str("[ ] "),
                        None => {}
                    }
                }
                Level::Item(item) => first.push_str(&" ".repeat(item.width)),
            }
        }
        if let Kind::Heading(depth) = self.kind {
            first.push_str(&"#".repeat(depth.into()));
            first.push(' ');
        }
        let later = later(&self.levels);
        let mut out = first;
        for (index, line) in self.lines.iter().enumerate() {
            if index > 0 {
                out.push('\n');
                out.push_str(if line.is_empty() {
                    later.trim_end()
                } else {
                    &later
                });
            }
            out.push_str(line);
        }
        out
    }
}

/// What starts the lines of a row after its first.
pub(crate) fn later(levels: &[Level]) -> String {
    levels
        .iter()
        .map(|level| match level {
            Level::Quote => "> ".to_owned(),
            Level::Item(item) => " ".repeat(item.width),
        })
        .collect()
}

/// What goes between two rows.
pub(crate) fn between(above: &Draft, below: &Draft) -> String {
    let same = above
        .levels
        .iter()
        .zip(&below.levels)
        .take_while(|(a, b)| match (a, b) {
            (Level::Quote, Level::Quote) => true,
            (Level::Item(a), Level::Item(b)) => a.id == b.id,
            _ => false,
        })
        .count();
    // the next item of a list, or the first of a list inside an item
    let tight = match (above.levels.get(same), below.levels.get(same)) {
        (Some(Level::Item(a)), Some(Level::Item(b))) => {
            b.first && !a.loose && !b.loose && a.marker.same_list(b.marker)
        }
        (None, Some(Level::Item(b))) => {
            // right under words, Markdown takes an item with none for the
            // line under a heading, and one numbered from 2 on for text
            let starts = !below.lines.iter().all(|line| line.trim().is_empty())
                && !matches!(b.marker, Marker::Number(number, _) if number != 1);
            b.first
                && (starts || above.kind != Kind::Paragraph || above.lines == [""])
                && !b.loose
                && same > 0
                && matches!(below.levels[same - 1], Level::Item(_))
                && above.kind != Kind::Block
        }
        _ => false,
    };
    if tight {
        return "\n".to_owned();
    }
    let shared = later(&below.levels[..same]);
    format!("\n{}\n", shared.trim_end())
}
