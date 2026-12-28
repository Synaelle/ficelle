// SPDX-License-Identifier: AGPL-3.0-or-later

//! Folded sections, `<details>`. Markdown ends its HTML at the first empty
//! line, so they are looked for before it is read.

use std::ops::Range;

/// A folded section.
#[derive(Debug)]
pub(crate) struct Fold {
    /// All of it, from its tag to the one that closes it.
    pub range: Range<usize>,
    /// The words of its first line.
    pub summary: Range<usize>,
    /// What is inside, after `</summary>` and before `</details>`.
    pub body: Range<usize>,
}

/// Whether `text` starts with `tag`, a sign that ends its name after it.
fn starts(text: &str, tag: &str) -> bool {
    text.get(..tag.len())
        .is_some_and(|own| own.eq_ignore_ascii_case(tag))
        && text[tag.len()..].starts_with(|c: char| c == '>' || c.is_whitespace())
}

/// Whether `text` opens a section.
pub(super) fn opens(text: &str) -> bool {
    starts(text, "<details")
}

/// Whether `text` only closes one.
pub(super) fn closes(text: &str) -> bool {
    text.trim_end().eq_ignore_ascii_case("</details>")
}

/// `line` without the bullets and numbers of the list items it starts.
fn unlisted(line: &str) -> &str {
    let mut own = line.trim_start_matches(' ');
    loop {
        let digits = own.bytes().take_while(u8::is_ascii_digit).count();
        let sign = if digits > 0 {
            ['.', ')', ')']
        } else {
            ['-', '*', '+']
        };
        match own[digits..].strip_prefix(sign) {
            Some(rest) if rest.starts_with(' ') => own = rest.trim_start_matches(' '),
            _ => return own,
        }
    }
}

/// Whether the note may have one.
fn any(source: &str) -> bool {
    source.contains("<details") || source.contains("<DETAILS") || source.contains("<Details")
}

/// The sections that are in no other, nor in a list or a quote: those have
/// something before their tags on each line.
pub(crate) fn folds(source: &str) -> Vec<Fold> {
    let mut out = Vec::new();
    if !any(source) {
        return out;
    }
    // the fence of a block of code, and whether it is in a list
    let mut fence: Option<(u8, usize, bool)> = None;
    let mut list = false;
    let mut depth = 0;
    let mut open = 0;
    let mut at = 0;
    for line in source.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let first = line.bytes().next().unwrap_or(b'\n');
        let edge = !first.is_ascii_whitespace();
        if edge && fence.is_some_and(|(.., inside)| inside) {
            // the list is over, and what is in it with it
            fence = None;
        }
        let own = unlisted(line);
        let item = own.len() < line.trim_start_matches(' ').len();
        if fence.is_none() && (item || edge) {
            list = item;
        }
        let mark = own.bytes().next().filter(|b| matches!(b, b'`' | b'~'));
        if let Some(mark) = mark.filter(|_| list || line.len() - own.len() < 4) {
            let own = own.trim_end();
            let len = own.bytes().take_while(|b| *b == mark).count();
            match fence {
                Some((sign, long, _)) if sign == mark && len >= long && own.len() == len => {
                    fence = None;
                }
                None if len > 2 && (mark == b'~' || !own[len..].contains('`')) => {
                    fence = Some((mark, len, list));
                }
                _ => {}
            }
        } else if fence.is_none() && opens(line) {
            if depth == 0 {
                open = start;
            }
            depth += 1;
        } else if fence.is_none() && depth > 0 && closes(line) {
            depth -= 1;
            if depth == 0 {
                let end = start + line.trim_end().len();
                out.extend(fold(source, open..end, start));
            }
        }
    }
    out
}

/// Where the words of the first line of a section are in `text`, that starts
/// with its tag, and where its own tags end. Between its tags there can be
/// the signs of a quote.
pub(super) fn head(text: &str) -> Option<(Range<usize>, usize)> {
    let tag = text.find('>')? + 1;
    let rest = text[tag..].trim_start_matches(|c: char| c == '>' || c.is_whitespace());
    if text[..tag].contains('\n') || !starts(rest, "<summary") {
        return None;
    }
    let from = text.len() - rest.len() + rest.find('>')? + 1;
    let len = text[from..].to_ascii_lowercase().find("</summary>")?;
    let words = &text[from..from + len];
    // Markdown ends its HTML at an empty line
    if parted(words) || parted(&text[tag..from]) {
        return None;
    }
    let end = from + len + "</summary>".len();
    // words after it would be lost to sight
    if !text[end..]
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .is_empty()
    {
        return None;
    }
    let lead = words.len() - words.trim_start().len();
    Some((
        from + lead..(from + words.trim_end().len()).max(from + lead),
        end,
    ))
}

/// Whether `text` has an empty line in it.
fn parted(text: &str) -> bool {
    let mut lines = text.split('\n');
    // the first and the last one go on
    lines.next();
    lines.next_back();
    lines.any(|line| line.trim().is_empty())
}

/// The parts of the section in `range`, closed by the line at `close`. One
/// with no first line of its own stays HTML.
fn fold(source: &str, range: Range<usize>, close: usize) -> Option<Fold> {
    let (summary, end) = head(&source[range.start..close])?;
    Some(Fold {
        summary: summary.start + range.start..summary.end + range.start,
        body: end + range.start..close,
        range,
    })
}
