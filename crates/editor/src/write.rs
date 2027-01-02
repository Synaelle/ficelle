// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rows back into Markdown. Only what an edit touches goes through here.
//! What is written is read again before it is used: the first way of writing
//! it that reads as what was meant is the one taken.

use std::fmt::Write as _;
use std::sync::Arc;

use crate::emoji::emoji;
use crate::parse::{blocks, columns, inset};
use crate::rich::{Link, Mark, Rich, Style};
use crate::row::{Align, Grid, Kind, Level, Marker, Row};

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

/// How rows are put back in the note, the first way that reads as meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// What is around them stays as written where it can.
    Kept,
    /// What parts them from the rows around them is written again.
    Parted,
    /// Their words are too, and those of the rows around them.
    Respelled,
    /// With no sign left in them that could be a mark.
    Escaped,
    /// And all that is in the same block.
    Whole,
}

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
        let starts = starts && kind.text();
        let mut written = fitted(marks(middle, italic, escape, starts), kind);
        if after.trim().is_empty() {
            written = unclosed(before, written, kind);
        }
        if reads(&format!("{before}{written}{after}"), whole, kind) {
            return Some(written);
        }
    }
    None
}

/// `written` as what it is in can hold it: a cell and the first line of a
/// section have no line breaks of their own, and a bar parts two cells.
fn fitted(written: String, kind: Kind) -> String {
    if kind.text() {
        return written;
    }
    let mut out = written.replace("  \n", "\n");
    if kind == Kind::Summary && out.contains("\\<") {
        // its end is looked for before anything in it is read
        let mut escaped = false;
        let mut plain = String::with_capacity(out.len() + 8);
        for sign in out.chars() {
            if sign == '<' && escaped {
                plain.pop();
                plain.push_str("&lt;");
            } else {
                plain.push(sign);
            }
            escaped = sign == '\\' && !escaped;
        }
        out = plain;
    }
    out = match kind {
        Kind::Title => out.replace('\n', " "),
        _ => out.replace('\n', "<br>"),
    };
    if !kind.cell() || !out.contains('|') {
        return out;
    }
    let mut barred = String::with_capacity(out.len() + 4);
    let mut escaped = false;
    for sign in out.chars() {
        if sign == '|' && !escaped {
            barred.push('\\');
        }
        escaped = sign == '\\' && !escaped;
        barred.push(sign);
    }
    barred
}

/// `written` at the end of a heading, after `before`: signs there would only
/// close it.
fn unclosed(before: &str, written: String, kind: Kind) -> String {
    let end = written.trim_end().len();
    let words = written[..end].trim_end_matches('#').len();
    let last = written[..words]
        .chars()
        .next_back()
        .or(before.chars().next_back());
    if matches!(kind, Kind::Heading(_)) && words < end && last.is_none_or(char::is_whitespace) {
        format!("{}\\{}", &written[..words], &written[words..])
    } else {
        written
    }
}

/// All the words of a row as Markdown, and what of them it says: where no
/// marks can say it (bold in the middle of a word, against a sign), or a tag
/// shown as written was broken, the words matter more than their style.
pub(crate) fn words(whole: &Rich, kind: Kind) -> (String, Rich) {
    // an empty last line is not Markdown's to keep
    let end = if kind.text() {
        whole.text().trim_end_matches('\n').len()
    } else {
        whole.len()
    };
    let mut whole = whole.slice(0..end);
    if matches!(kind, Kind::Heading(_) | Kind::Title) {
        // a heading that is underlined can have two lines, one after `##` only
        // one
        whole = whole.on_one_line();
    }
    if let Some(written) = inline("", &whole, "", &whole, kind) {
        return (written, whole);
    }
    for change in [
        (|style| style.raw = false) as fn(&mut Style),
        |style| {
            *style = Style {
                link: style.link.take(),
                atom: style.atom.take(),
                ..Style::default()
            }
        },
        |style| {
            *style = Style {
                atom: style.atom.take(),
                ..Style::default()
            }
        },
    ] {
        whole = whole.restyled(0..whole.len(), change);
        if let Some(written) = inline("", &whole, "", &whole, kind) {
            return (written, whole);
        }
    }
    let plain = Rich::plain(whole.spelled());
    let written = inline("", &plain, "", &plain, kind)
        .unwrap_or_else(|| fitted(marks(&plain, '*', Escape::All, true), kind));
    (written, plain)
}

/// Whether `source` alone is one row of `kind` that says `whole`.
fn reads(source: &str, whole: &Rich, kind: Kind) -> bool {
    if whole.is_empty() {
        return source.is_empty();
    }
    let line = match kind {
        // one of two lines is underlined
        Kind::Heading(depth) if source.contains('\n') => {
            format!("{source}\n{}", if depth == 1 { "===" } else { "---" })
        }
        Kind::Heading(depth) => format!("{} {source}", "#".repeat(depth.into())),
        Kind::Cell { .. } | Kind::Title | Kind::Summary => {
            let text = match kind {
                Kind::Cell { .. } => format!("| {source} |\n| --- |"),
                Kind::Title => format!("> [!note] {source}"),
                _ => format!("<details>\n<summary>{source}</summary>\n\n</details>"),
            };
            return matches!(blocks(&text).as_slice(),
                [block] if block.rows.len() == 1 && block.rows[0].rich.reads_as(whole));
        }
        _ => source.to_owned(),
    };
    match blocks(&line).as_slice() {
        [block] => match block.rows.as_slice() {
            [row] => row.kind == kind && row.levels.is_empty() && row.rich.reads_as(whole),
            rows => {
                // each line of a paragraph is a row
                let own = |row: &Arc<Row>| row.kind == kind && row.levels.is_empty();
                kind == Kind::Paragraph && rows.iter().all(own) && joined(rows).reads_as(whole)
            }
        },
        _ => false,
    }
}

/// The words of rows that are one paragraph, without the spaces that end a
/// line.
fn joined(rows: &[Arc<Row>]) -> Rich {
    let mut out = Rich::default();
    for (index, row) in rows.iter().enumerate() {
        if index > 0 {
            out.push("\n", &Style::default());
        }
        out.append(
            &row.rich
                .slice(0..row.rich.text().trim_end_matches(' ').len()),
        );
    }
    out
}

/// The marks a style needs around it, the outermost first.
#[derive(Clone, PartialEq, Eq)]
enum Open {
    Link(Arc<Link>),
    Mark(Mark),
}

fn wanted(style: &Style) -> Vec<Open> {
    let mut open = Vec::new();
    if let Some(link) = style.link.as_ref().filter(|link| !link.bare) {
        open.push(Open::Link(link.clone()));
    }
    // code has no marks inside it, only around
    let marks = [Mark::Underline, Mark::Strike, Mark::Bold, Mark::Italic];
    open.extend(
        marks
            .into_iter()
            .filter(|mark| style.has(*mark))
            .map(Open::Mark),
    );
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
                Open::Mark(Mark::Underline) => out.push_str("<u>"),
                Open::Mark(Mark::Strike) => out.push_str("~~"),
                Open::Mark(Mark::Bold) => out.push_str("**"),
                Open::Mark(_) => out.push(italic),
            }
            open.push(mark);
        }
        let words = &rich.text()[range.clone()];
        if let Some(atom) = &style.atom {
            for _ in words.chars() {
                out.push_str(&atom.written);
            }
        } else if style.raw {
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
        Open::Mark(Mark::Underline) => out.push_str("</u>"),
        Open::Mark(Mark::Strike) => out.push_str("~~"),
        Open::Mark(Mark::Bold) => out.push_str("**"),
        Open::Mark(_) => out.push(italic),
        Open::Link(link) => {
            out.push_str("](");
            address(out, &link.url, &link.title);
            out.push(')');
        }
    }
}

/// What goes between the round brackets of a link or a picture.
pub(crate) fn address(out: &mut String, url: &str, title: &str) {
    let plain = !url.is_empty()
        && !url.contains([' ', '<', '>', '\n'])
        && url.matches('(').count() == url.matches(')').count();
    if plain {
        out.push_str(url);
    } else {
        out.push('<');
        let url = url.replace('<', "\\<").replace('>', "\\>");
        out.push_str(&url.replace('\n', " "));
        out.push('>');
    }
    if !title.is_empty() {
        out.push_str(" \"");
        out.push_str(&title.replace('\\', "\\\\").replace('"', "\\\""));
        out.push('"');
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
                || matches!(sign, Some('#' | '-' | '+' | '>' | '=' | '*' | '|' | ':'))
                    && digits == 0
            {
                out.push_str(&line[..digits]);
                out.push('\\');
                line = &line[digits..];
                let first = line.chars().next().map_or(0, char::len_utf8);
                out.push_str(&line[..first]);
                line = &line[first..];
            }
        }
        for (at, sign) in line.char_indices() {
            let named = sign == ':' && names_emoji(&line[at + 1..]);
            if escape == Escape::All
                && (named
                    || matches!(
                        sign,
                        '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '~' | '$' | '&'
                    ))
            {
                out.push('\\');
            }
            out.push(sign);
        }
    }
}

/// Whether what follows a colon makes it one of an emoji's name.
fn names_emoji(rest: &str) -> bool {
    rest.split_once(':')
        .is_some_and(|(name, _)| emoji(name).is_some())
}

/// A row to write: what it is and its own Markdown, one entry a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Draft {
    pub kind: Kind,
    pub levels: Vec<Level>,
    pub lines: Vec<String>,
    pub grid: Option<Arc<Grid>>,
    /// What it says.
    pub rich: Rich,
}

impl Draft {
    /// `row` as it is in `source`, its block's text.
    pub fn of(row: &Row, source: &str) -> Self {
        // the fences and the tags around it are part of it
        let whole = match row.kind {
            Kind::Code | Kind::Summary => {
                let first = marks_before(&source[row.lines.clone()], &row.levels);
                row.lines.start + first..row.lines.end
            }
            _ => row.inline.clone(),
        };
        let mut lines: Vec<String> = source[whole]
            .split('\n')
            .enumerate()
            .map(|(index, line)| {
                let line = line.strip_suffix('\r').unwrap_or(line);
                let line = if index == 0 {
                    line
                } else {
                    &line[inset(line, &row.levels)..]
                };
                if index > 0 && row.styled() && row.kind != Kind::Summary {
                    line.trim_start().to_owned()
                } else {
                    line.to_owned()
                }
            })
            .collect();
        if row.kind == Kind::Summary {
            // set in by more than it needs, it would be in what comes above it
            let blank = lines[0].len() - lines[0].trim_start().len();
            lines[0].drain(..blank);
        }
        if row.kind == Kind::Code {
            // one the note's end closes has a fence only once something comes
            // under it
            let fence = lines[0].trim_start();
            let sign = fence
                .chars()
                .next()
                .filter(|sign| matches!(sign, '`' | '~'));
            if let Some(sign) = sign {
                let long = fence.len() - fence.trim_start_matches(sign).len();
                let closes = |line: &String| {
                    let own = line.trim();
                    own.len() >= long && own.trim_start_matches(sign).is_empty()
                };
                if lines.len() < 2 || !lines.last().is_some_and(closes) {
                    lines.push(fence[..long].to_owned());
                }
            }
        }
        Self {
            kind: row.kind,
            levels: row.levels.clone(),
            lines,
            grid: row.grid.clone(),
            rich: row.rich.clone(),
        }
    }

    /// A line of text with nothing in it.
    pub fn nothing(levels: Vec<Level>) -> Self {
        Self {
            kind: Kind::Paragraph,
            levels,
            lines: vec![String::new()],
            grid: None,
            rich: Rich::default(),
        }
    }

    /// Gives it words, its kind and all it is in kept.
    pub fn say(&mut self, rich: &Rich) {
        match self.kind {
            Kind::Code => {
                *self = self.fenced(rich.text());
                return;
            }
            Kind::Math | Kind::Block => {
                self.rich = rich.clone();
                self.lines = rich.text().split('\n').map(str::to_owned).collect();
                return;
            }
            _ => {}
        }
        if self.kind == Kind::Paragraph && rich.text() == "\u{a0}" {
            // alone on its line it says that the line is empty
            self.rich = Rich::default();
            self.lines = vec![String::new()];
            return;
        }
        let (written, rich) = words(&rich.settled(), self.kind);
        self.rich = rich;
        self.lines = if self.kind == Kind::Summary {
            let text = self.lines.join("\n");
            let lower = text.to_ascii_lowercase();
            // its tags stay as written
            let from = lower
                .find("<summary")
                .and_then(|at| Some(at + lower[at..].find('>')? + 1));
            let to = lower.rfind("</summary>");
            let around = from.zip(to).filter(|(from, to)| from <= to);
            let (before, after) = around
                .map_or(("<details>\n<summary>", "</summary>"), |(from, to)| {
                    (&text[..from], &text[to..])
                });
            format!("{before}{written}{after}")
        } else {
            written
        }
        .split('\n')
        .map(str::to_owned)
        .collect();
    }

    /// A block of code.
    pub fn code(levels: Vec<Level>, language: &str, text: &str) -> Self {
        // a word with a backtick in it can only follow the other fence
        let sign = if language.contains('`') { '~' } else { '`' };
        let mut long = 2;
        for line in text.split('\n') {
            let line = line.trim_start();
            long = long.max(line.len() - line.trim_start_matches(sign).len());
        }
        let fence = sign.to_string().repeat(long + 1);
        let mut lines = vec![format!("{fence}{language}")];
        lines.extend(text.split('\n').map(str::to_owned));
        lines.push(fence);
        Self {
            kind: Kind::Code,
            levels,
            lines,
            grid: None,
            rich: Rich::plain(text),
        }
    }

    /// `text` in this block of code.
    fn fenced(&self, text: &str) -> Self {
        let line = self.lines[0].trim_start();
        let word = line.trim_start_matches(['`', '~']);
        let word = if word.len() < line.len() {
            word.trim()
        } else {
            ""
        };
        Self::code(self.levels.clone(), word, text)
    }

    /// The same, written as if it had never been: what it said in the lines
    /// of the note can say something else where it goes. With `all`, no sign
    /// in it is left that could be a mark there.
    pub fn respell(&mut self, all: bool) {
        // after a checkbox there is only text
        let task = matches!(self.levels.last(), Some(Level::Item(item)) if item.first && item.task.is_some());
        if task && matches!(self.kind, Kind::Heading(_)) {
            self.kind = Kind::Paragraph;
        }
        for level in &mut self.levels {
            if let Level::Item(item) = level {
                item.width -= std::mem::take(&mut item.lead);
            }
        }
        // the tags of a section, broken where they were, can be one here
        if all && self.kind == Kind::Block && self.rich.text().to_lowercase().contains("details") {
            self.kind = Kind::Paragraph;
            self.rich = Rich::plain(self.rich.text());
        }
        match self.kind {
            Kind::Code => *self = self.fenced(self.rich.text()),
            // `- ---` is one line across, not one in an item
            Kind::Divider if self.levels.is_empty() && !all => self.lines = vec!["---".to_owned()],
            Kind::Divider => self.lines = vec!["___".to_owned()],
            Kind::Math | Kind::Block if all => {
                // a tab is as wide as what is before it lets it be
                self.rich = self.rich.with('\t', "    ");
                let lines = self.rich.text().split('\n');
                self.lines = lines.map(str::to_owned).collect();
            }
            Kind::Math | Kind::Block => {}
            _ => {
                let rich = std::mem::take(&mut self.rich);
                self.say(&rich);
                if all && self.kind != Kind::Summary {
                    let plain = Rich::plain(self.rich.spelled());
                    for rich in [self.rich.without_addresses(), plain] {
                        let written = fitted(marks(&rich, '*', Escape::All, true), self.kind);
                        let written = unclosed("", written, self.kind);
                        // `[^1]:` at the start of a line is no mark
                        let note = written.starts_with("[^") && written.contains("]:");
                        if !note && reads(&written, &rich, self.kind) {
                            self.lines = written.split('\n').map(str::to_owned).collect();
                            self.rich = rich;
                            break;
                        }
                    }
                }
            }
        }
    }

    /// Whether it has nothing to show.
    pub fn blank(&self) -> bool {
        self.levels.is_empty() && self.says_nothing()
    }

    /// Whether it is an empty line, in a quote or not.
    fn says_nothing(&self) -> bool {
        self.kind == Kind::Paragraph && self.lines.iter().all(|line| line.trim().is_empty())
    }

    /// Makes it the first row of the items it is in that `above` is not, or
    /// those would have none. False when there is no such item.
    pub fn lead(&mut self, above: Option<&Self>) -> bool {
        let mut led = false;
        let mut together = true;
        let depths = self.levels.len();
        for (depth, level) in self.levels.iter_mut().enumerate() {
            let last = above.and_then(|above| above.levels.get(depth));
            together &= last.is_some_and(|last| last.same(level));
            if let Level::Item(item) = level
                && !together
                && !item.first
            {
                item.first = true;
                led = true;
            }
            // after a checkbox there are only words
            if let Level::Item(item) = level
                && item.first
                && item.task.is_some()
                && (depth + 1 < depths || !self.kind.text())
            {
                item.task = None;
            }
        }
        led
    }

    /// Whether `below` on the line right under this would be more of what it
    /// is in: Markdown needs an empty line between them.
    pub fn takes_in(&self, below: &Self) -> bool {
        let same = self.levels.iter().zip(&below.levels);
        let depth = same.take_while(|(a, b)| a.same(b)).count();
        let inside = depth > 0 && matches!(self.levels[depth - 1], Level::Item(_));
        let empty = |row: &Self| {
            row.levels.len() == depth && row.rich.is_empty() && row.kind == Kind::Paragraph
        };
        if inside || empty(self) || empty(below) {
            return false;
        }
        let (own, next) = (&self.levels[depth..], below.levels.get(depth));
        if let (Some(Level::Item(a)), Some(Level::Item(b))) = (own.first(), next)
            && a.marker.same_list(b.marker)
        {
            return false;
        }
        if self.kind.cell()
            && below.kind.cell()
            && !matches!(below.kind, Kind::Cell { line: 0, column: 0 })
        {
            return false;
        }
        let quote = |level: Option<&Level>| matches!(level, Some(Level::Quote | Level::Callout(_)));
        if quote(own.first()) && quote(next) {
            return true;
        }
        let fold = own.iter().any(|level| matches!(level, Level::Fold(_)));
        if fold || self.kind == Kind::Block {
            return true;
        }
        let line = self.kind.ends_itself() && self.kind != Kind::Paragraph;
        if own.is_empty() && (line || matches!(self.kind, Kind::Title | Kind::Summary)) {
            return false;
        }
        match next {
            // a list only starts under words with the number 1
            Some(Level::Item(item)) => {
                item.first
                    && match item.marker {
                        Marker::Number(number, _) => number != 1,
                        Marker::Bullet(_) => false,
                        Marker::Note => true,
                    }
            }
            Some(Level::Fold(_)) => true,
            Some(_) => false,
            None => match below.kind {
                Kind::Math | Kind::Block => true,
                Kind::Paragraph | Kind::Cell { .. } => !own.is_empty() || !self.kind.text(),
                _ => false,
            },
        }
    }

    /// What both are in.
    pub fn shared(&self, other: &Self) -> Vec<Level> {
        let levels = self.levels.iter().zip(&other.levels);
        levels
            .take_while(|(a, b)| a.same(b))
            .map(|(_, b)| b.clone())
            .collect()
    }

    /// Whether it is an empty line that says so, `&nbsp;`.
    fn held(&self) -> bool {
        self.kind == Kind::Paragraph
            && self.rich.is_empty()
            && !self.says_nothing()
            && !matches!(self.levels.last(), Some(Level::Item(_)))
    }

    /// Whether its lines are read as a row each, or as something else.
    fn parts(&self) -> bool {
        let item = matches!(self.levels.last(), Some(Level::Item(_)));
        self.kind == Kind::Paragraph
            && !item
            && self.rich.text().contains('\n')
            && !matches!(blocks(&self.lines.join("\n")).as_slice(),
                [block] if block.rows.len() == 1
                    && block.rows[0].kind == Kind::Paragraph
                    && block.rows[0].rich.reads_as(&self.rich))
    }

    /// The same as a row for each of its lines, where those are rows.
    pub fn by_line(self) -> Vec<Self> {
        if !self.parts() {
            return vec![self];
        }
        let mut levels = self.levels;
        let mut out = Vec::new();
        let mut from = 0;
        for line in self.rich.text().split('\n') {
            let mut draft = Self::nothing(levels.clone());
            draft.say(&self.rich.slice(from..from + line.len()));
            out.push(draft);
            from += line.len() + 1;
            for level in &mut levels {
                if let Level::Item(item) = level {
                    item.first = false;
                }
            }
        }
        out
    }

    /// Writes the line breaks of a row that has some so that it stays one.
    pub fn keep_together(&mut self) {
        if self.parts() {
            let lines = self.lines.clone();
            let last = lines.len() - 1;
            for line in &mut self.lines[..last] {
                line.truncate(line.trim_end_matches(' ').len());
                line.push('\\');
            }
            if self.parts() {
                self.lines = lines;
            }
        }
    }

    /// Whether an item it is in is further in than its list needs.
    pub fn set_in(&self) -> bool {
        self.levels
            .iter()
            .any(|level| matches!(level, Level::Item(item) if item.lead > 0))
    }

    /// Whether both are in one item.
    pub fn shares_item(&self, other: &Self) -> bool {
        let mut levels = self.levels.iter().zip(&other.levels);
        levels.any(|(a, b)| matches!(a, Level::Item(_)) && a.same(b))
    }

    /// Gives an empty line a space that Markdown keeps.
    pub fn hold_open(&mut self) {
        let task = matches!(self.levels.last(), Some(Level::Item(item)) if item.task.is_some());
        // today's app would show the name of the space after a checkbox
        let space = if task { "\u{a0}" } else { "&nbsp;" };
        self.lines = vec![space.to_owned()];
    }

    /// Whether it is an empty line that Markdown would not keep between
    /// `above` and `next`: in an item, or parting two lists that would be one.
    pub fn hollow(&self, above: Option<&Self>, next: Option<&Self>, way: Way) -> bool {
        if self.kind != Kind::Paragraph || self.lines.iter().any(|line| !line.trim().is_empty()) {
            return false;
        }
        let depth = self.levels.len();
        // what is around it at this depth, when it is in all that this is in
        let beside = |other: Option<&Self>| {
            let other = other?;
            let same = self
                .levels
                .iter()
                .zip(&other.levels)
                .filter(|(a, b)| a.same(b));
            (same.count() == depth).then(|| other.levels.get(depth).cloned())
        };
        let listed = |level: Option<Option<Level>>| matches!(level, Some(Some(Level::Item(_))));
        match self.levels.last() {
            // the words of an item are the next ones it finds, but for those
            // of another item
            Some(Level::Item(item)) if item.first => {
                // `* * *` is a line across the note
                matches!(way, Way::Escaped | Way::Whole)
                    || beside(next).is_some_and(|level| !matches!(level, Some(Level::Item(_))))
            }
            Some(Level::Item(_)) => true,
            _ => {
                let blank = next.is_some_and(Self::blank);
                let before = listed(beside(next)) || blank;
                listed(beside(above)) && (before || way != Way::Parted) && way != Way::Kept
            }
        }
    }

    /// Whether `row` is what this was meant to be.
    pub fn is_shown(&self, row: &Row) -> bool {
        let level = |(meant, own): (&Level, &Level)| match (meant, own) {
            (Level::Item(a), Level::Item(b)) => {
                (a.marker, a.task, &a.label, a.first) == (b.marker, b.task, &b.label, b.first)
            }
            (Level::Callout(a), Level::Callout(b)) => a.mark == b.mark,
            (Level::Quote, Level::Quote) | (Level::Fold(_), Level::Fold(_)) => true,
            _ => false,
        };
        row.kind == self.kind
            && row.levels.len() == self.levels.len()
            && self.levels.iter().zip(&row.levels).all(level)
            && row.rich.reads_as(&self.rich)
    }

    pub fn write(&self) -> String {
        let mut first = String::new();
        for level in &self.levels {
            match level {
                Level::Quote | Level::Callout(_) => first.push_str("> "),
                Level::Fold(_) => {}
                Level::Item(item) if item.first => {
                    let marker = item.sign();
                    first.push_str(&" ".repeat(item.lead));
                    first.push_str(&marker);
                    let room = item.width.saturating_sub(item.lead + marker.len()).max(1);
                    first.push_str(&" ".repeat(room));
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
        if let (Kind::Title, Some(Level::Callout(callout))) = (self.kind, self.levels.last()) {
            first.push_str(&callout.mark);
            if self.lines != [""] {
                first.push(' ');
            }
        }
        if let (Kind::Cell { line, column }, Some(grid)) = (self.kind, &self.grid) {
            let mut out = if (line, column) == (0, 0) {
                first + "| "
            } else {
                String::new()
            };
            out.push_str(&self.lines[0]);
            if (line + 1, column + 1) == (grid.lines, grid.columns.len()) {
                out.push_str(if self.lines == [""] { "|" } else { " |" });
                if line == 0 {
                    out.push('\n');
                    out.push_str(&later(&self.levels));
                    out.push_str(&rule(&grid.columns));
                }
            }
            return out;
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
            Level::Quote | Level::Callout(_) => "> ".to_owned(),
            Level::Fold(_) => String::new(),
            Level::Item(item) => " ".repeat(item.width),
        })
        .collect()
}

/// What stands before the words of a row's first line, in bytes.
pub(crate) fn marks_before(line: &str, levels: &[Level]) -> usize {
    let mut at = 0;
    for level in levels {
        if let Level::Item(item) = level
            && item.first
        {
            let rest = line[at..].trim_start_matches([' ', '\t']);
            at = line.len() - rest.len();
            at += item.sign().len().min(rest.len());
            let to =
                columns(&line[..at]) + item.width.saturating_sub(item.lead + item.sign().len());
            while columns(&line[..at]) < to && line[at..].starts_with([' ', '\t']) {
                at += 1;
            }
            if item.task.is_some() {
                at += line[at..].find(']').map_or(0, |found| found + 1);
                at += usize::from(line[at..].starts_with(' '));
            }
        } else {
            at += inset(&line[at..], std::slice::from_ref(level));
        }
    }
    at
}

/// The line under the header of a table.
pub(crate) fn rule(columns: &[Align]) -> String {
    let mut out = "|".to_owned();
    for column in columns {
        out.push_str(match column {
            Align::None => " --- |",
            Align::Left => " :--- |",
            Align::Center => " :---: |",
            Align::Right => " ---: |",
        });
    }
    out
}

/// What closes the folded sections that `above` is in and what is under it
/// is not: `same` counts the levels they share.
fn closed(above: &Draft, same: usize) -> String {
    let mut out = String::new();
    for (depth, level) in above.levels.iter().enumerate().skip(same).rev() {
        if matches!(level, Level::Fold(_)) {
            let around = later(&above.levels[..depth]);
            let _ = write!(out, "\n{}\n{around}</details>", around.trim_end());
        }
    }
    out
}

/// What goes between two rows, or after the last one.
pub(crate) fn between(above: &Draft, below: Option<&Draft>) -> String {
    let Some(below) = below else {
        return closed(above, 0);
    };
    let same = above
        .levels
        .iter()
        .zip(&below.levels)
        .take_while(|(a, b)| a.same(b))
        .count();
    if let (Kind::Cell { line, .. }, Kind::Cell { line: next, column }) = (above.kind, below.kind)
        && let Some(grid) = &above.grid
        && (next, column) != (0, 0)
    {
        let end = if above.lines == [""] { "| " } else { " | " };
        if line == next {
            return end.to_owned();
        }
        let around = later(&below.levels);
        let mut out = format!("{}\n{around}", end.trim_end_matches(' '));
        if line == 0 {
            out.push_str(&rule(&grid.columns));
            out.push('\n');
            out.push_str(&around);
        }
        return out + "| ";
    }
    if above.kind == Kind::Title && same == above.levels.len() {
        return "\n".to_owned();
    }
    let closers = closed(above, same);
    if !closers.is_empty() {
        let item = same > 0 && matches!(above.levels[same - 1], Level::Item(_));
        if !item && !above.takes_in(below) && !below.held() {
            return closers + "\n";
        }
        let shared = later(&below.levels[..same]);
        return format!("{closers}\n{}\n", shared.trim_end());
    }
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
                && matches!(&below.levels[same - 1], Level::Item(item) if item.marker != Marker::Note)
                && !matches!(
                    above.kind,
                    Kind::Block | Kind::Code | Kind::Math | Kind::Cell { .. }
                )
        }
        _ => false,
    };
    if tight {
        return "\n".to_owned();
    }
    // only some rows need an empty line between them, and it is a row then
    let item = |level: Option<&Level>| matches!(level, Some(Level::Item(_)));
    let inside = same > 0 && item(above.levels.get(same - 1));
    let list = match (above.levels.get(same), below.levels.get(same)) {
        (Some(Level::Item(a)), Some(Level::Item(b))) => a.marker.same_list(b.marker),
        _ => false,
    };
    let held = above.held() || below.held() || above.kind == Kind::Summary;
    if !inside && !list && !held && !above.takes_in(below) {
        return "\n".to_owned();
    }
    let shared = later(&below.levels[..same]);
    format!("\n{}\n", shared.trim_end())
}
