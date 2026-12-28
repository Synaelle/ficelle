// SPDX-License-Identifier: AGPL-3.0-or-later

//! CSS and SCSS.

use super::Token;
use super::scan::{Scan, listed};

/// The two ways to write styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sheet {
    Css,
    /// With `//` comments, `$names` and `#{ }`.
    Scss,
}

pub(super) fn css(scan: &mut Scan<'_>, sheet: Sheet) {
    let mut open = 0_usize;
    while !scan.done() {
        if comment(scan, sheet) {
            continue;
        }
        match scan.byte(scan.at) {
            b'{' => open += 1,
            b'}' => open = open.saturating_sub(1),
            b'@' => {
                rule(scan, sheet);
                continue;
            }
            byte if byte == b';' || byte.is_ascii_whitespace() => {}
            _ => {
                let end = part_end(scan, sheet);
                let part = &scan.code[scan.at..end];
                let value = match scan.byte(end) {
                    b'{' => part.trim_end().ends_with(':'),
                    b'}' | b';' => true,
                    _ => open > 0 || part.contains(": "),
                };
                if value {
                    declaration(scan, end, sheet);
                } else {
                    selector(scan, end, sheet);
                }
                scan.at = scan.at.max(end);
                continue;
            }
        }
        scan.at += 1;
    }
}

/// Where the selector or the value at the reading place ends.
fn part_end(scan: &Scan<'_>, sheet: Sheet) -> usize {
    let mut at = scan.at;
    while at < scan.code.len() {
        match scan.byte(at) {
            b'{' | b'}' | b';' => return at,
            quote @ (b'"' | b'\'') => at = scan.quote_end(at + 1, quote, b'\\', false),
            b'/' if scan.has(at, "/*") => at = scan.after(at + 2, "*/"),
            b'/' if sheet == Sheet::Scss && opens_comment(scan, at) => at = scan.line_end(at),
            b'#' if scan.byte(at + 1) == b'{' => at = scan.find(at + 2, b"}\n;") + 1,
            // an address can have a `;`
            b'(' if scan.code[..at].ends_with("url") => at = scan.find(at, b")\n"),
            _ => at += 1,
        }
    }
    scan.code.len()
}

/// Whether the `//` at `at` is a comment and not in an address.
fn opens_comment(scan: &Scan<'_>, at: usize) -> bool {
    scan.has(at, "//") && (at == 0 || scan.byte(at - 1) != b':')
}

fn comment(scan: &mut Scan<'_>, sheet: Sheet) -> bool {
    let at = scan.at;
    let end = if scan.has(at, "/*") {
        scan.after(at + 2, "*/")
    } else if sheet == Sheet::Scss && opens_comment(scan, at) {
        scan.line_end(at)
    } else {
        return false;
    };
    scan.take(end, Token::Comment);
    true
}

/// `@media (width: 40rem)`, up to its `{` or `;`.
fn rule(scan: &mut Scan<'_>, sheet: Sheet) {
    let name = scan.word_with(scan.at + 1, b"-");
    scan.take(name, Token::Keyword);
    let end = part_end(scan, sheet);
    while scan.at < end {
        if value(scan, sheet) {
            continue;
        }
        let word = scan.word_with(scan.at, b"-");
        if word == scan.at {
            scan.skip();
        } else if scan.byte(word) == b':' {
            scan.take(word, Token::Number);
        } else if listed("and not only or", &scan.code[scan.at..word], true) {
            scan.take(word, Token::Keyword);
        } else {
            scan.at = word;
        }
    }
}

/// `margin: 0 auto`
fn declaration(scan: &mut Scan<'_>, end: usize, sheet: Sheet) {
    let name = scan.word_with(scan.at, b"-");
    let known = scan.byte(scan.past_blanks(name)) == b':';
    if known {
        scan.take(name, Token::Number);
    }
    while scan.at < end {
        if value(scan, sheet) {
            continue;
        }
        if scan.byte(scan.at) == b'-' && scan.byte(scan.at + 1).is_ascii_digit() {
            // `-1px`, only the number has a colour
            scan.at += 1;
            continue;
        }
        let word = scan.word_with(scan.at, b"-");
        if word == scan.at {
            scan.skip();
        } else if scan.byte(word) != b'(' {
            scan.at = word;
        } else {
            let address = scan.code[scan.at..word].eq_ignore_ascii_case("url");
            scan.take(word, Token::Keyword);
            if address && !matches!(scan.byte(word + 1), b'"' | b'\'') {
                scan.at += 1;
                let end = scan.find(word + 1, b")\n").min(end).max(word + 1);
                scan.take(end, Token::Text);
            }
        }
    }
}

/// What a declaration and a rule have in common: comments, texts, numbers,
/// colours, `$names` and `!important`.
fn value(scan: &mut Scan<'_>, sheet: Sheet) -> bool {
    if comment(scan, sheet) {
        return true;
    }
    let at = scan.at;
    match scan.byte(at) {
        quote @ (b'"' | b'\'') => {
            let end = scan.quote_end(at + 1, quote, b'\\', false);
            scan.take(end, Token::Text);
        }
        b'#' => {
            let end = scan.over(at + 1, |byte| byte.is_ascii_hexdigit());
            if (4..=9).contains(&(end - at)) {
                scan.take(end, Token::Number);
            } else {
                scan.at += 1;
            }
        }
        b'!' if scan.has(at, "!important") => scan.take(at + 10, Token::Comment),
        b'$' => scan.at = scan.word_with(at + 1, b"-"),
        _ => return number(scan),
    }
    true
}

fn number(scan: &mut Scan<'_>) -> bool {
    let at = scan.at;
    let digit = at + usize::from(scan.byte(at) == b'.');
    if !scan.byte(digit).is_ascii_digit() {
        return false;
    }
    let end = scan.number_end(at, 0);
    let unit = usize::from(scan.byte(end) == b'%');
    scan.take(end + unit, Token::Number);
    true
}

/// `main > a[href]:hover`
fn selector(scan: &mut Scan<'_>, end: usize, sheet: Sheet) {
    // the words in `:nth-child(odd)` are no tags
    let mut plain = 0;
    while scan.at < end {
        let at = scan.at;
        if comment(scan, sheet) || number(scan) {
            continue;
        }
        let next = scan.word_with(at + 1, b"-");
        match scan.byte(at) {
            b'[' => {
                let end = scan.find(at, b"]\n").min(end);
                scan.take((end + 1).min(scan.code.len()), Token::Text);
            }
            b':' => {
                scan.at = next.min(end);
                let name = &scan.code[at + 1..scan.at];
                if at >= plain && ["nth", "lang", "dir"].iter().any(|n| name.starts_with(n)) {
                    plain = scan.find(at, b")");
                }
            }
            b'#' if scan.byte(at + 1) == b'{' => scan.at = scan.find(at, b"}\n"),
            b'.' | b'#' | b'&' | b'%' | b'$' | b'\\' => scan.at = next.min(end),
            _ => {
                let word = scan.word_with(at, b"-");
                if word == at {
                    scan.skip();
                } else if at < plain || scan.code[at..word].contains('-') {
                    scan.at = word;
                } else {
                    scan.take(word, Token::Keyword);
                }
            }
        }
    }
}
