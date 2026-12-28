// SPDX-License-Identifier: AGPL-3.0-or-later

//! HTML and XML with the script and style inside, and Markdown.

use super::Token;
use super::code::colour;
use super::scan::Scan;
use super::script::{JAVASCRIPT, TYPESCRIPT};
use super::style::{Sheet, css};

/// How many styled words can be inside of each other.
const DEEPEST: u8 = 4;

/// Signs the name of a tag or of a value in it can have.
pub(super) const NAME: &[u8] = b".:-";

pub(super) fn xml(scan: &mut Scan<'_>) {
    while !scan.done() {
        scan.at = scan.find(scan.at, b"<&");
        let at = scan.at;
        if scan.byte(at) == b'&' {
            entity(scan);
        } else if scan.has(at, "<!--") {
            let end = scan.after(at + 4, "-->");
            scan.take(end, Token::Comment);
        } else if scan.has(at, "<![CDATA[") {
            scan.at = scan.after(at, "]]>");
        } else if scan.has(at, "<?") {
            let end = scan.after(at, "?>");
            scan.take(end, Token::Comment);
        } else if scan.has(at, "<!") {
            // a `[` holds more of them
            let sign = scan.find(at, b">[");
            let shut = if scan.byte(sign) == b'[' { "]>" } else { ">" };
            let end = scan.after(sign, shut);
            scan.take(end, Token::Comment);
        } else if scan.has(at, "</") {
            let end = scan.word_with(at + 2, NAME);
            scan.at += 2;
            scan.take(end, Token::Title);
        } else if scan.letter(at + 1) {
            tag(scan);
        } else {
            scan.at = (at + 1).min(scan.code.len());
        }
    }
}

/// `&amp;`
pub(super) fn entity(scan: &mut Scan<'_>) {
    let at = scan.at;
    let name = at + 1 + usize::from(scan.byte(at + 1) == b'#');
    let end = scan.over(name, |byte| byte.is_ascii_alphanumeric());
    if end > name && scan.byte(end) == b';' {
        scan.take(end + 1, Token::Number);
    } else {
        scan.at += 1;
    }
}

/// A tag that opens, and the script or style it holds.
fn tag(scan: &mut Scan<'_>) {
    let name = scan.at + 1;
    let end = scan.word_with(name, NAME);
    let next = scan.byte(end);
    let shut = scan.has(end, "/>");
    if !(shut || next == b'>' || next.is_ascii_whitespace() || end == scan.code.len()) {
        scan.at = end;
        return;
    }
    scan.at = name;
    scan.take(end, Token::Title);
    let mut value = false;
    while !scan.done() {
        let at = scan.at;
        let word = scan.word_with(at, NAME);
        match scan.byte(at) {
            b'>' => break,
            b'<' => return,
            b'=' => {
                value = true;
                scan.at += 1;
                continue;
            }
            byte if byte.is_ascii_whitespace() => {
                scan.at += 1;
                continue;
            }
            quote @ (b'"' | b'\'') if value => {
                let end = scan.quote_end(at + 1, quote, 0, true);
                scan.take(end, Token::Text);
            }
            // code, in Svelte
            b'{' => scan.at = scan.bracket_end(at).unwrap_or(at + 1),
            _ if value => {
                let end = scan.over(at, |byte| {
                    !byte.is_ascii_whitespace() && !b"\"'=<>`".contains(&byte)
                });
                scan.take(end.max(at), Token::Text);
                if end == at {
                    scan.skip();
                }
            }
            _ if word > at => scan.take(word, Token::Number),
            _ => scan.skip(),
        }
        value = false;
    }
    let tag = &scan.code[end..scan.at];
    let typed = tag.contains("\"ts\"") || tag.contains("\"tsx\"") || tag.contains("'ts'");
    let name = &scan.code[name..end];
    let script = name.eq_ignore_ascii_case("script");
    if tag.ends_with('/') || !(script || name.eq_ignore_ascii_case("style")) {
        return;
    }
    scan.at = (scan.at + 1).min(scan.code.len());
    let close = if script { "</script" } else { "</style" };
    let end = scan.after(scan.at, close);
    let end = if scan.code[scan.at..end].ends_with(close) {
        end - close.len()
    } else {
        end
    };
    scan.within(end, |scan| {
        if !script {
            css(scan, Sheet::Css);
        } else if typed {
            colour(scan, &TYPESCRIPT);
        } else {
            colour(scan, &JAVASCRIPT);
        }
    });
}

pub(super) fn markdown(scan: &mut Scan<'_>) {
    // an indented line is code only after an empty one
    let mut empty = true;
    while !scan.done() {
        let from = scan.at;
        let end = scan.line_end(from);
        let text = scan.past_blanks(from);
        let next = (end + 1).min(scan.code.len());
        let was_empty = std::mem::replace(&mut empty, text >= end);
        let line = &scan.code[from..end];
        let mark = scan.byte(text);
        if empty || (was_empty && (line.starts_with("    ") || line.starts_with('\t'))) {
            // nothing, or code
            empty |= was_empty;
        } else if scan.has(text, "```") || scan.has(text, "~~~") {
            scan.at = fence_end(scan, text, next);
            continue;
        } else if heading(line) {
            scan.take(end, Token::Title);
        } else if mark == b'>' && scan.byte(text + 1).is_ascii_whitespace() {
            scan.take(end, Token::Comment);
        } else if rule(line) {
            // a line across
        } else if underline(scan, next) && !matches!(mark, b'-' | b'|') {
            let end = scan.line_end(next);
            scan.take(end, Token::Title);
            scan.at = (end + 1).min(scan.code.len());
            continue;
        } else {
            scan.at = after_bullet(scan, text);
            scan.within(end, |scan| words(scan, None, 0));
        }
        scan.at = next;
    }
}

fn heading(line: &str) -> bool {
    let words = line.trim_start_matches('#');
    let level = line.len() - words.len();
    (1..=6).contains(&level) && (words.is_empty() || words.starts_with([' ', '\t']))
}

/// `---`, `* * *`
fn rule(line: &str) -> bool {
    let mut signs = line.bytes().filter(|byte| !byte.is_ascii_whitespace());
    let Some(first) = signs.next() else {
        return false;
    };
    let mut count = 1;
    matches!(first, b'-' | b'*' | b'_')
        && signs.all(|sign| {
            count += 1;
            sign == first
        })
        && count > 2
}

/// Whether the line at `from` makes a heading of the one above it.
fn underline(scan: &Scan<'_>, from: usize) -> bool {
    let line = scan.code[from..scan.line_end(from)].trim_end();
    line.len() > 1 && (line.bytes().all(|b| b == b'=') || line.bytes().all(|b| b == b'-'))
}

/// Past the code between two rows of the signs at `open`.
fn fence_end(scan: &Scan<'_>, open: usize, mut line: usize) -> usize {
    let sign = scan.byte(open);
    let count = scan.over(open, |byte| byte == sign) - open;
    while line < scan.code.len() {
        let from = scan.past_blanks(line);
        let to = scan.over(from, |byte| byte == sign);
        let end = scan.line_end(line);
        line = (end + 1).min(scan.code.len());
        if to - from >= count && scan.past_blanks(to) >= end {
            break;
        }
    }
    line
}

fn after_bullet(scan: &Scan<'_>, from: usize) -> usize {
    let digits = scan.over(from, |byte| byte.is_ascii_digit());
    let end = match scan.byte(digits) {
        b'.' | b')' if digits > from => digits + 1,
        b'-' | b'*' | b'+' if digits == from => from + 1,
        _ => return from,
    };
    if scan.byte(end).is_ascii_whitespace() {
        end
    } else {
        from
    }
}

/// Colours the words of one line, `base` where nothing else is found.
fn words(scan: &mut Scan<'_>, base: Option<Token>, depth: u8) {
    // what was looked for and is not in the line is not looked for again
    let mut missing: Vec<&str> = Vec::new();
    let mut missing_code: Vec<usize> = Vec::new();
    let mut shut = scan.at;
    while !scan.done() {
        let from = scan.at;
        let at = scan.find(from, b"\\`*_[<&");
        if let Some(base) = base {
            scan.paint(from, at, base);
        }
        scan.at = at;
        match scan.byte(at) {
            b'`' => {
                let open = scan.over(at, |byte| byte == b'`');
                scan.at = open;
                if missing_code.contains(&(open - at)) {
                    continue;
                }
                match code_end(scan, open, open - at) {
                    Some(end) => scan.at = end,
                    None => missing_code.push(open - at),
                }
            }
            b'*' | b'_' => {
                let mark = ["***", "___", "**", "__", "*", "_"]
                    .into_iter()
                    .find(|mark| scan.has(at, mark))
                    .unwrap_or("*");
                let inner = at + mark.len();
                let end = if missing.contains(&mark) || depth >= DEEPEST || !opens(scan, at, inner)
                {
                    None
                } else {
                    let end = closing(scan, inner, mark);
                    if end.is_none() {
                        missing.push(mark);
                    }
                    end
                };
                let Some(end) = end else {
                    scan.at = inner;
                    continue;
                };
                let style = if mark.len() > 1 {
                    Token::Strong
                } else {
                    Token::Emphasis
                };
                scan.take(inner, style);
                scan.within(end, |scan| words(scan, Some(style), depth + 1));
                scan.take(end + mark.len(), style);
            }
            b'[' => {
                if shut <= at {
                    shut = scan.find(at, b"]");
                }
                let sign = scan.byte(shut + 1);
                let close = if sign == b'(' { ")" } else { "]" };
                scan.at += 1;
                if shut == at + 1 || missing.contains(&close) {
                    // no words to click on
                } else if sign == b':' && scan.opens_line(at) {
                    scan.take(shut, Token::Number);
                    scan.at = scan.code.len();
                } else if matches!(sign, b'(' | b'[') {
                    let end = scan.after(shut + 2, close);
                    if !scan.code[shut + 2..end].ends_with(close) {
                        missing.push(close);
                        continue;
                    }
                    scan.take(shut, Token::Text);
                    if sign == b'[' {
                        scan.at = shut + 2;
                        scan.take(end - 1, Token::Number);
                    }
                    scan.at = end;
                }
            }
            b'<' if !missing.contains(&">") => {
                let end = scan.after(at, ">");
                if !scan.code[at..end].ends_with('>') {
                    missing.push(">");
                }
                let name = at + 1 + usize::from(scan.byte(at + 1) == b'/');
                if missing.contains(&">") || !scan.byte(name).is_ascii_alphabetic() {
                    scan.at += 1;
                } else {
                    scan.within(end, xml);
                }
            }
            b'&' => entity(scan),
            b'\\' => {
                scan.at += 1;
                if !scan.done() {
                    scan.skip();
                }
            }
            0 if at >= scan.code.len() => {}
            _ => scan.at += 1,
        }
    }
}

/// Past the inline code opened by `count` signs before `from`.
fn code_end(scan: &Scan<'_>, from: usize, count: usize) -> Option<usize> {
    let mut at = from;
    while at < scan.code.len() {
        at = scan.find(at, b"`");
        let end = scan.over(at, |byte| byte == b'`');
        if end - at == count {
            return Some(end);
        }
        at = end;
    }
    None
}

/// Whether the mark between `at` and `inner` can start styled words.
fn opens(scan: &Scan<'_>, at: usize, inner: usize) -> bool {
    let next = scan.byte(inner);
    next != 0
        && !next.is_ascii_whitespace()
        && next != scan.byte(at)
        && !(scan.byte(at) == b'_' && scan.in_word(at))
}

/// Where the `mark` that ends the words from `from` is.
fn closing(scan: &Scan<'_>, from: usize, mark: &str) -> Option<usize> {
    let sign = mark.as_bytes()[0];
    let mut at = from;
    loop {
        at = scan.find(at, &[sign, b'`']);
        if at >= scan.code.len() {
            return None;
        }
        let end = scan.over(at, |byte| byte == scan.byte(at));
        if scan.byte(at) == b'`' {
            at = code_end(scan, end, end - at).unwrap_or(end);
            continue;
        }
        let run = end - at;
        let fits = run == mark.len() || run > 2;
        let inside = sign == b'_' && scan.wordy(end);
        if fits && !inside && !scan.byte(at - 1).is_ascii_whitespace() {
            return Some(end - mark.len());
        }
        at = end;
    }
}
