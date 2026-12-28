// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is read line by line or holds only values: JSON, YAML, INI, diffs
//! and Dockerfiles.

use super::Token;
use super::scan::{Scan, listed};
use super::shell::bash;

pub(super) fn json(scan: &mut Scan<'_>) {
    while !scan.done() {
        let at = scan.at;
        match scan.byte(at) {
            quote @ (b'"' | b'\'') => {
                let end = scan.quote_end(at + 1, quote, b'\\', false);
                let key = scan.byte(scan.past_space(end)) == b':';
                scan.take(end, if key { Token::Number } else { Token::Text });
            }
            b'/' if scan.has(at, "//") => {
                let end = scan.line_end(at);
                scan.take(end, Token::Comment);
            }
            b'/' if scan.has(at, "/*") => {
                let end = scan.after(at + 2, "*/");
                scan.take(end, Token::Comment);
            }
            b'-' if scan.byte(at + 1).is_ascii_digit() => {
                let end = scan.number_end(at + 1, 0);
                scan.take(end, Token::Number);
            }
            byte if byte.is_ascii_digit() => {
                let end = scan.number_end(at, 0);
                scan.take(end, Token::Number);
            }
            _ => {
                let end = scan.word_end(at);
                if listed("Infinity NaN false null true", &scan.code[at..end], false) {
                    scan.take(end, Token::Number);
                } else if end > at {
                    scan.at = end;
                } else {
                    scan.skip();
                }
            }
        }
    }
}

pub(super) fn diff(scan: &mut Scan<'_>) {
    const HEADS: &[&str] = &[
        "@@", "---", "+++", "***", "===", "index", "Index: ", "diff ",
    ];
    while !scan.done() {
        let from = scan.at;
        let end = scan.line_end(from);
        if HEADS.iter().any(|head| scan.has(from, head)) {
            // what follows `@@ -1,2 +1,2 @@` is a line of the file
            let place = scan.code[from..end].rfind(" @@").map(|at| from + at + 3);
            let to = place.filter(|_| scan.has(from, "@@ ")).unwrap_or(end);
            scan.take(to, Token::Comment);
        } else if matches!(scan.byte(from), b'+' | b'!') {
            scan.take(end, Token::Text);
        } else if scan.byte(from) == b'-' {
            scan.take(end, Token::Deletion);
        }
        scan.at = (end + 1).min(scan.code.len());
    }
}

pub(super) fn dockerfile(scan: &mut Scan<'_>) {
    const RUNS: &str = "add cmd copy entrypoint healthcheck label run shell volume workdir";
    const OTHERS: &str = "arg env expose from maintainer onbuild stopsignal user";
    let mut starts = true;
    while !scan.done() {
        let at = scan.at;
        match scan.byte(at) {
            b'\n' => {
                starts = true;
                scan.at += 1;
            }
            b'#' if scan.opens_line(at) => {
                let end = scan.line_end(at);
                scan.take(end, Token::Comment);
            }
            quote @ (b'"' | b'\'') => {
                let end = scan.quote_end(at + 1, quote, b'\\', false);
                scan.take(end, Token::Text);
            }
            byte if byte.is_ascii_digit() => {
                let end = scan.number_end(at, 0);
                scan.take(end, Token::Number);
            }
            _ => {
                let end = scan.word_end(at);
                let word = &scan.code[at..end];
                if starts && listed(RUNS, word, true) {
                    scan.take(end, Token::Keyword);
                    let mut line = scan.line_end(end);
                    while line < scan.code.len() && scan.code[..line].ends_with('\\') {
                        line = scan.line_end(line + 1);
                    }
                    scan.within(line, bash);
                } else if starts && listed(OTHERS, word, true) {
                    scan.take(end, Token::Keyword);
                    // `ONBUILD` has another one after it
                    starts = scan.code[at..end].eq_ignore_ascii_case("onbuild");
                } else if end > at {
                    starts = false;
                    scan.at = end;
                } else {
                    scan.skip();
                }
            }
        }
    }
}

pub(super) fn ini(scan: &mut Scan<'_>) {
    // how many `[` of a list are open, and whether a value is next
    let mut open = 0_usize;
    let mut value = false;
    while !scan.done() {
        let at = scan.at;
        let byte = scan.byte(at);
        let starts = scan.opens_line(at);
        match byte {
            b'\n' => {
                value = open > 0;
                scan.at += 1;
            }
            b' ' | b'\t' | b'\r' => scan.at += 1,
            b'#' | b';' if starts || scan.byte(at - 1).is_ascii_whitespace() => {
                let end = scan.line_end(at);
                scan.take(end, Token::Comment);
            }
            b'[' if starts && open == 0 => {
                let end = scan.find(at, b"]\n");
                let end = scan.over(end, |byte| byte == b']');
                scan.take(end, Token::Title);
            }
            b'[' => {
                open += 1;
                scan.at += 1;
            }
            b']' => {
                open = open.saturating_sub(1);
                scan.at += 1;
            }
            b'=' => {
                value = true;
                scan.at += 1;
            }
            b'{' | b',' => {
                // `{ width = 40 }` has keys of its own
                value = open > 0 && byte == b',';
                scan.at += 1;
            }
            b'"' | b'\'' => {
                let long = if byte == b'"' { "\"\"\"" } else { "'''" };
                let end = if scan.has(at, long) {
                    scan.after(at + 3, long)
                } else {
                    let escape = if byte == b'"' { b'\\' } else { 0 };
                    scan.quote_end(at + 1, byte, escape, false)
                };
                let key = scan.byte(scan.past_blanks(end)) == b'=';
                scan.take(end, if key { Token::Number } else { Token::Text });
            }
            _ => {
                let signs: &[u8] = if value { b".:+-" } else { b".-" };
                let end = scan.word_with(at, signs);
                let word = &scan.code[at..end];
                let key = scan.byte(scan.past_blanks(end)) == b'='
                    || (!value && word.ends_with('.') && scan.byte(end) == b'"');
                let known = value && (number(word) || listed(SWITCHES, word, true));
                if end == at {
                    scan.skip();
                } else if key || known {
                    scan.take(end, Token::Number);
                } else {
                    scan.at = end;
                }
            }
        }
    }
}

const SWITCHES: &str = "false no off on true yes";

/// Whether `word` is a number, a date or a time.
fn number(word: &str) -> bool {
    let digits = word.trim_start_matches(['+', '-']);
    let hex = digits
        .get(..2)
        .is_some_and(|start| matches!(start, "0x" | "0b" | "0o"));
    let signs: &[u8] = if hex { b"abcdefABCDEFxo_" } else { b"._:+-eTZ" };
    digits.starts_with(|first: char| first.is_ascii_digit())
        && digits
            .bytes()
            .all(|byte| byte.is_ascii_digit() || signs.contains(&byte))
}

pub(super) fn yaml(scan: &mut Scan<'_>) {
    // how many `[` and `{` are open
    let mut open = 0_usize;
    while !scan.done() {
        let from = scan.at;
        let end = scan.line_end(from);
        let start = scan.past_blanks(from);
        if open == 0 && scan.code[from..end].trim_end() == "---" {
            scan.take(end, Token::Comment);
        }
        scan.at = scan.at.max(start.min(end));
        while open == 0 && matches!(scan.byte(scan.at), b'-' | b'?') {
            if !scan.byte(scan.at + 1).is_ascii_whitespace() {
                break;
            }
            scan.at = scan.past_blanks(scan.at + 1);
        }
        key(scan, end, open > 0);
        while scan.at < end {
            let at = scan.at;
            match scan.byte(at) {
                b' ' | b'\t' | b'\r' => scan.at += 1,
                b'#' if at == from || scan.byte(at - 1).is_ascii_whitespace() => {
                    scan.take(end, Token::Comment);
                }
                b'{' if scan.has(at, "{{") => {
                    let close = scan.code[at..end].find("}}").map_or(end, |to| at + to + 2);
                    scan.take(close, Token::Text);
                }
                b'{' | b'[' => {
                    open += 1;
                    scan.at = scan.past_blanks(at + 1);
                    key(scan, end, true);
                }
                b'}' | b']' if open > 0 => {
                    open -= 1;
                    scan.at += 1;
                }
                b',' if open > 0 => {
                    scan.at = scan.past_blanks(at + 1);
                    key(scan, end, true);
                }
                b'"' => {
                    let end = scan.quote_end(at + 1, b'"', b'\\', false);
                    scan.take(end, Token::Text);
                }
                b'\'' => {
                    let end = scan.quote_end(at + 1, b'\'', 0, false);
                    scan.take(end, Token::Text);
                }
                sign @ (b'&' | b'*' | b'!') => {
                    let word = scan.over(at, |byte| !byte.is_ascii_whitespace()).min(end);
                    let kind = sign == b'!';
                    scan.take(word, if kind { Token::Title } else { Token::Comment });
                }
                b'|' | b'>' if open == 0 && block(&scan.code[at + 1..end]) => {
                    let close = block_end(scan, start - from, end);
                    scan.take(close, Token::Text);
                }
                _ => scalar(scan, end, open > 0),
            }
        }
        if scan.byte(scan.at) == b'\n' {
            scan.at += 1;
        }
    }
}

/// Whether `rest` is what can follow the sign of a text over several lines.
fn block(rest: &str) -> bool {
    let rest = rest.trim_start_matches(|sign: char| sign.is_ascii_digit() || "+-".contains(sign));
    rest.trim().is_empty() || rest.trim_start().starts_with('#')
}

/// Past the lines from `end` on that are set in more than `indent`.
fn block_end(scan: &Scan<'_>, indent: usize, end: usize) -> usize {
    let mut last = end;
    let mut at = end;
    while at < scan.code.len() {
        let line = at + 1;
        let start = scan.past_blanks(line);
        at = scan.line_end(line);
        if start < at {
            if start - line <= indent {
                break;
            }
            last = at;
        }
    }
    last
}

/// Colours the key at the reading place, if there is one before `end`.
fn key(scan: &mut Scan<'_>, end: usize, inside: bool) {
    let at = scan.at;
    let mut colon = match scan.byte(at) {
        b'{' | b'[' | b'#' | b'&' | b'!' | b'|' | b'>' => return,
        quote @ (b'"' | b'\'') => scan.quote_end(at + 1, quote, b'\\', false),
        _ => at,
    };
    if colon == at {
        while colon < end {
            let byte = scan.byte(colon);
            let next = scan.byte(colon + 1);
            if (byte == b':' && (next == 0 || next.is_ascii_whitespace()))
                || (byte == b'#' && colon > at && scan.byte(colon - 1) == b' ')
                || (inside && b",[]{}".contains(&byte))
            {
                break;
            }
            colon += 1;
        }
    }
    if colon < end && scan.byte(colon) == b':' {
        scan.take(colon + 1, Token::Number);
    }
}

/// A value without quotes, up to a comment or the next value.
fn scalar(scan: &mut Scan<'_>, end: usize, inside: bool) {
    let at = scan.at;
    let mut to = at;
    while to < end {
        let byte = scan.byte(to);
        if (byte == b'#' && to > at && scan.byte(to - 1).is_ascii_whitespace())
            || (inside && b",[]{}".contains(&byte))
        {
            break;
        }
        to += 1;
    }
    let word = scan.code[at..to].trim_end();
    if word.is_empty() {
        scan.skip();
        return;
    }
    let known = number(word) || listed("false no null true yes ~", word, true);
    let end = at + word.len();
    scan.take(end, if known { Token::Number } else { Token::Text });
}
