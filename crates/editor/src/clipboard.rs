// SPDX-License-Identifier: AGPL-3.0-or-later

//! What other apps put on the clipboard, as Markdown. A page is read the way
//! a browser would show it and written as a note would say it: its words,
//! lists, tables and links, without its colours and sizes. And the other way
//! round, what is copied from a note as a page.

mod blocks;
mod css;
mod hints;
mod html;
mod out;
mod page;
mod table;
#[cfg(test)]
mod tests;
mod words;

use blocks::Block;
pub use out::to_html;
use words::{Place, Span};

/// Whether plain text was meant as Markdown.
#[must_use]
pub fn looks_like_markdown(text: &str) -> bool {
    text.split(['\n', '\r'])
        .any(|line| starts_block(line) || has_marks(line))
}

/// A heading, a list item, a quote, a fence, a row of a table or a rule.
fn starts_block(line: &str) -> bool {
    let own = line.trim_start_matches(' ');
    if line.len() - own.len() > 3 {
        return false;
    }
    let spaced = |rest: &str| rest.starts_with([' ', '\t']);
    let run = |sign: char| own.len() - own.trim_start_matches(sign).len();
    let digits = own.bytes().take_while(u8::is_ascii_digit).count();
    let end = own.trim_end_matches([' ', '\t']);
    let rule = |sign: char| {
        end.matches(sign).count() > 2 && end.chars().all(|c| c == sign || c == ' ' || c == '\t')
    };
    match own.chars().next() {
        Some('#') => run('#') < 7 && spaced(&own[run('#')..]),
        Some('>') => true,
        Some('`') => run('`') > 2,
        Some('~') => run('~') > 2,
        Some('|') => end.len() > 1 && end.ends_with('|'),
        Some('0'..='9') => {
            digits < 10 && own[digits..].starts_with(['.', ')']) && spaced(&own[digits + 1..])
        }
        Some(sign @ ('-' | '*')) => spaced(&own[1..]) || rule(sign),
        Some('+') => spaced(&own[1..]),
        Some('_') => rule('_'),
        _ => false,
    }
}

/// Bold, struck words, code, a link, a picture or a link between notes.
fn has_marks(line: &str) -> bool {
    pairs(line, '*', 2)
        || pairs(line, '_', 2)
        || pairs(line, '~', 2)
        || pairs(line, '`', 1)
        || has_link(line)
}

/// `[words](address)` or `[[note]]`.
fn has_link(line: &str) -> bool {
    let mut from = 0;
    // no address before here has an end
    let mut endless = 0;
    for (at, _) in line.match_indices(']') {
        let words = &line[from..at];
        let after = &line[at + 1..];
        from = at + 1;
        let note = words.find("[[").is_some_and(|open| open + 2 < words.len());
        if note && after.starts_with(']') {
            return true;
        }
        if at < endless || !words.contains('[') || !after.starts_with('(') {
            continue;
        }
        let address = &after[1..];
        let len = address
            .find(|c: char| c == ')' || c.is_whitespace())
            .unwrap_or(address.len());
        if len > 0 && address[len..].starts_with(')') {
            return true;
        }
        endless = at + 2 + len;
    }
    false
}

/// Whether words stand between two runs of at least `width` times `sign`,
/// against both.
fn pairs(line: &str, sign: char, width: usize) -> bool {
    let mut open = false;
    let mut at = 0;
    while let Some(found) = line[at..].find(sign) {
        let words = &line[at..at + found];
        let start = at + found;
        let run = line[start..].len() - line[start..].trim_start_matches(sign).len();
        at = start + run;
        let code = sign == '`';
        let after = line[at..].chars().next();
        if open && run >= width && (code || !words.ends_with(char::is_whitespace)) {
            return true;
        }
        let before = words.chars().next_back();
        // `__` inside a word is a part of it
        let inside = sign == '_' && before.is_some_and(char::is_alphanumeric);
        let opens = after.is_some_and(|c| code || !c.is_whitespace());
        open = run >= width && opens && !inside;
    }
    false
}

/// `html` as Markdown. `plain` is the plain text beside it on the clipboard,
/// used to put back the empty lines a page showed.
#[must_use]
pub fn from_html(html: &str, plain: Option<&str>) -> String {
    // Windows says where the page is before it starts
    let html = if html.starts_with("Version:") {
        html.find('<').map_or("", |at| &html[at..])
    } else {
        html
    };
    let mut blocks = page::read(html);
    // a note says its empty lines by itself
    if let Some(plain) = plain
        && !html.contains("data-pm-slice")
    {
        blocks = with_blanks(blocks, plain);
    }
    blocks::written(&page::trimmed(blocks))
}

/// Plain text as Markdown that reads as exactly that text, each line a
/// paragraph of its own, empty lines kept. With `even` off, an empty line is
/// what parts two paragraphs, and a line stays in its own.
#[must_use]
pub fn from_plain(text: &str, even: bool) -> String {
    if !even {
        let text = lines(text).collect::<Vec<_>>().join("\n");
        let parts = text.split("\n\n").map(|part| {
            let lines: Vec<_> = part
                .trim_matches('\n')
                .split('\n')
                .map(plain_line)
                .collect();
            lines.join("\\\n")
        });
        return parts.collect::<Vec<_>>().join("\n\n");
    }
    // past the blank line between two paragraphs, two line breaks are an
    // empty row, and so is an empty paragraph between two others
    let lines: Vec<String> = lines(text).map(plain_line).collect();
    lines.join("\n\n")
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .flat_map(|line| line.split('\r'))
}

fn plain_line(line: &str) -> String {
    let words = line.trim_start_matches([' ', '\t']);
    if words.is_empty() {
        return String::new();
    }
    // Markdown drops the spaces a line starts with, or makes code of them
    let mut text: String = line[..line.len() - words.len()]
        .chars()
        .map(|sign| {
            if sign == '\t' {
                "\u{a0}\u{a0}\u{a0}\u{a0}"
            } else {
                "\u{a0}"
            }
        })
        .collect();
    text.extend(words.chars().filter(|c| !c.is_control() || *c == '\t'));
    words::written(&[Span::words(&text)], Place::Paragraph)
}

/// `text` with each run of spaces as one, up to `most` signs.
fn folded(text: &str, most: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    for word in text.split_whitespace() {
        if count >= most {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
            count += 1;
        }
        let kept = word.chars().take(most.saturating_sub(count));
        let before = out.len();
        out.extend(kept);
        count += out[before..].chars().count();
    }
    out
}

/// `blocks` with the empty lines `plain` has between them. A page parts its
/// paragraphs with room its HTML says nothing of, or with empty elements
/// nobody sees, and the plain text beside it has the lines as they were shown.
fn with_blanks(blocks: Vec<Block>, plain: &str) -> Vec<Block> {
    // a block is known by its first words, which the start of a line has
    let lines: Vec<String> = lines(plain).map(|line| folded(line, 200)).collect();
    let words = |line: &String| !line.is_empty();
    let from = lines.iter().position(words).unwrap_or(0);
    let to = lines.iter().rposition(words).unwrap_or(0);
    if !lines[from..=to].iter().any(String::is_empty) {
        return blocks;
    }
    let mut out: Vec<Block> = Vec::with_capacity(blocks.len());
    let mut at = 0;
    // words the text does not have would be looked for in all of it, each time
    let mut looks = 1_000_000;
    for block in blocks {
        let start = folded(&block.start(), 40);
        let found = if start.is_empty() {
            None
        } else {
            let left = &lines[at..];
            let found = left.iter().take(looks.min(500)).position(|line| {
                line.starts_with(&start)
                    || line.contains(&start) && (start.len() > 9 || matches!(block, Block::List(_)))
            });
            looks -= found.map_or(left.len().min(looks).min(500), |found| found + 1);
            found.map(|found| at + found)
        };
        if let Some(found) = found {
            let above = lines[at..found].iter().rev();
            let blank = above.take_while(|line| line.is_empty()).count();
            while matches!(out.last(), Some(Block::Blank)) {
                out.pop();
            }
            if found > blank {
                out.extend((0..blank).map(|_| Block::Blank));
            }
            at = (found + block.height()).min(lines.len());
        }
        out.push(block);
    }
    out
}
