// SPDX-License-Identifier: AGPL-3.0-or-later

//! Bash and PowerShell, where a word is most of the time only a word.

use super::Token;
use super::scan::{Scan, listed};
use super::words;

pub(super) fn bash(scan: &mut Scan<'_>) {
    // the name that ends a text which starts on the next line
    let mut here: Option<&str> = None;
    let code = scan.code;
    if scan.at == 0 && scan.has(0, "#!") {
        let end = scan.line_end(0);
        scan.take(end, Token::Comment);
    }
    while !scan.done() {
        let at = scan.at;
        let before = at.checked_sub(1).map_or(b'\n', |last| scan.byte(last));
        match scan.byte(at) {
            b'\n' => {
                scan.at += 1;
                if let Some(mark) = here.take() {
                    let end = here_end(scan, mark);
                    scan.take(end, Token::Text);
                }
            }
            b'#' if before.is_ascii_whitespace() || matches!(before, b';' | b'(') => {
                let end = scan.line_end(at);
                scan.take(end, Token::Comment);
            }
            b'\\' => {
                scan.at += 1;
                if !scan.done() {
                    scan.skip();
                }
            }
            b'"' => {
                let end = quoted_end(scan);
                scan.take(end, Token::Text);
            }
            b'\'' => {
                let end = scan.quote_end(at + 1, b'\'', 0, true);
                scan.take(end, Token::Text);
            }
            b'(' if scan.byte(at + 1) == b'(' => sum(scan),
            b'$' => {
                scan.at += 1 + usize::from(matches!(scan.byte(at + 1), b'{' | b'#' | b'?' | b'$'));
                scan.at = scan.word_end(scan.at);
            }
            b'<' if scan.has(at, "<<<") => scan.at += 3,
            b'<' if scan.has(at, "<<") => {
                let dash = usize::from(scan.byte(at + 2) == b'-');
                let mut name = scan.past_blanks(at + 2 + dash);
                let quoted = matches!(scan.byte(name), b'\'' | b'"' | b'\\');
                name += usize::from(quoted);
                let end = scan.word_end(name);
                scan.at = name;
                if end > name {
                    here = Some(&code[name..end]);
                    scan.take(end, Token::Text);
                    scan.at += usize::from(quoted && matches!(scan.byte(end), b'\'' | b'"'));
                }
            }
            _ => word(scan, before),
        }
    }
}

/// A word of the shell, which has all but the signs that split commands.
fn word(scan: &mut Scan<'_>, before: u8) {
    let at = scan.at;
    let ends = b" \t\r\n;|&()<>\"'`$\\=";
    let end = scan.find(at, ends);
    if end == at {
        scan.skip();
        return;
    }
    let word = &scan.code[at..end];
    let open = scan.past_blanks(end);
    let starts = before.is_ascii_whitespace() || b";|&(`".contains(&before);
    if starts && scan.byte(open) == b'(' && scan.byte(scan.past_blanks(open + 1)) == b')' {
        scan.take(end, Token::Title);
    } else if !starts || scan.byte(end) == b'=' {
        scan.at = end;
    } else if matches!(word, "true" | "false") {
        scan.take(end, Token::Number);
    } else if listed(words::BASH_KEYWORDS, word, false) {
        scan.take(end, Token::Keyword);
        if word == "function" {
            scan.at = scan.past_blanks(end);
            let name = scan.word_with(scan.at, b"-");
            scan.take(name, Token::Title);
        }
    } else {
        scan.at = end;
    }
}

/// `(( count + 1 ))`, the only place where a number has a colour.
fn sum(scan: &mut Scan<'_>) {
    let end = scan.line_end(scan.at);
    let end = scan.code[scan.at..end]
        .find("))")
        .map_or(end, |at| scan.at + at + 2);
    while scan.at < end {
        if scan.byte(scan.at).is_ascii_digit() {
            let number = scan.number_end(scan.at, b'#').min(end);
            scan.take(number, Token::Number);
        } else {
            let word = scan.word_end(scan.at).min(end);
            if word > scan.at {
                scan.at = word;
            } else {
                scan.skip();
            }
        }
    }
}

/// Where the text in `"` at the reading place ends, past the commands in it
/// that have texts of their own.
fn quoted_end(scan: &Scan<'_>) -> usize {
    let mut open = vec![b'"'];
    let mut at = scan.at + 1;
    while at < scan.code.len() {
        let byte = scan.byte(at);
        let text = open.last() == Some(&b'"');
        at += 1;
        match byte {
            b'\\' => at += 1,
            b'"' if text => {
                open.pop();
                if open.is_empty() {
                    return at;
                }
            }
            b'"' => open.push(b'"'),
            b'$' if text && scan.byte(at) == b'(' => {
                open.push(b')');
                at += 1;
            }
            b'(' if !text => open.push(b')'),
            b')' if !text => {
                open.pop();
            }
            _ => {}
        }
    }
    scan.code.len()
}

/// Past the line that is only `mark`.
fn here_end(scan: &Scan<'_>, mark: &str) -> usize {
    let mut line = scan.at;
    while line < scan.code.len() {
        let end = scan.line_end(line);
        if scan.code[line..end].trim() == mark {
            return end;
        }
        line = end + 1;
    }
    scan.code.len()
}

pub(super) fn powershell(scan: &mut Scan<'_>) {
    while !scan.done() {
        let at = scan.at;
        match scan.byte(at) {
            b'#' => {
                let end = scan.line_end(at);
                scan.take(end, Token::Comment);
            }
            b'<' if scan.has(at, "<#") => {
                let end = scan.after(at, "#>");
                scan.take(end, Token::Comment);
            }
            b'`' => {
                scan.at += 1;
                if !scan.done() {
                    scan.skip();
                }
            }
            quote @ (b'"' | b'\'') => {
                let escape = if quote == b'"' { b'`' } else { 0 };
                let end = scan.quote_end(at + 1, quote, escape, true);
                scan.take(end, Token::Text);
            }
            b'@' if matches!(scan.byte(at + 1), b'"' | b'\'') => {
                let close = if scan.byte(at + 1) == b'"' {
                    "\n\"@"
                } else {
                    "\n'@"
                };
                let end = scan.after(at, close);
                scan.take(end, Token::Text);
            }
            b'@' if matches!(scan.byte(at + 1), b'{' | b'(') => scan.take(at + 1, Token::Keyword),
            b'$' => {
                let end = scan.word_with(at + 1, b":");
                if listed("$false $null $true", &scan.code[at..end], true) {
                    scan.take(end, Token::Number);
                } else if scan.code[at..end].eq_ignore_ascii_case("$this") {
                    scan.take(end, Token::Keyword);
                } else {
                    scan.at = end;
                }
            }
            b'[' => kind(scan),
            b'-' if scan.letter(at + 1) && !scan.in_word(at) => {
                let end = scan.word_with(at + 1, b"-");
                if listed(OPERATORS, &scan.code[at + 1..end], true) {
                    scan.at = end;
                } else {
                    scan.take(end, Token::Number);
                }
            }
            _ => command(scan),
        }
    }
}

/// Words after a `-` that compare, the others name what a command is given.
const OPERATORS: &str = "and as band bnot bor bxor ccontains ceq cge cgt cle clike clt cmatch cne \
    cnotcontains cnotlike cnotmatch contains creplace csplit eq f ge gt icontains ieq ige igt ile \
    ilike ilt imatch in ine inotcontains inotlike inotmatch ireplace is isnot isplit join le like \
    lt match ne not notcontains notin notlike notmatch or replace shl shr split xor";

/// The type in `[string]`.
fn kind(scan: &mut Scan<'_>) {
    scan.at += 1;
    let end = scan.word_with(scan.at, b".");
    if !scan.letter(scan.at) || !matches!(scan.byte(end), b']' | b'[' | b'(') {
        return;
    }
    let known = listed(words::POWERSHELL_TYPES, &scan.code[scan.at..end], true);
    let token = if known { Token::Keyword } else { Token::Title };
    scan.take(end, token);
}

/// The name of a command, a keyword or a number.
fn command(scan: &mut Scan<'_>) {
    let at = scan.at;
    if scan.byte(at).is_ascii_digit() {
        let end = scan.number_end(at, 0);
        scan.take(end, Token::Number);
        return;
    }
    if !scan.letter(at) {
        scan.skip();
        return;
    }
    let end = scan.word_with(at, b"-.");
    let word = scan.code[at..end].trim_end_matches(['-', '.']);
    let end = at + word.len();
    let verb = word.split_once('-').map(|(verb, _)| verb);
    if verb.is_some_and(|verb| listed(words::POWERSHELL_VERBS, verb, true))
        || (listed(words::POWERSHELL_KEYWORDS, word, true) && !scan.code[..at].ends_with('.'))
    {
        let names = listed("class enum function", word, true);
        scan.take(end, Token::Keyword);
        if names {
            scan.at = scan.past_blanks(end);
            let name = scan.word_with(scan.at, b"-:");
            scan.take(name, Token::Title);
        }
    } else {
        scan.at = end;
    }
}
