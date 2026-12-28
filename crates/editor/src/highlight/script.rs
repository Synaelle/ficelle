// SPDX-License-Identifier: AGPL-3.0-or-later

//! JavaScript and TypeScript, with the tags that can be written in them.

use super::Token;
use super::code::{Frame, Grammar, Habit, Lexer, Quote};
use super::markup::{NAME, entity};
use super::words;

const HABITS: &[Habit] = &[Habit::Calls, Habit::Classes, Habit::Constants, Habit::Keys];

const LITERALS: &str = "Infinity NaN false null true undefined";

pub(super) static JAVASCRIPT: Grammar = Grammar {
    words: &[
        (Token::Title, "JSON"),
        (Token::Number, LITERALS),
        (Token::Keyword, words::JS_KEYWORDS),
    ],
    heads: "class function",
    members: &["."],
    quotes: &[
        Quote::line("\""),
        Quote::line("'"),
        Quote::new("`", "`", b'\\', true, Some(("${", b'}'))),
    ],
    habits: HABITS,
    special: script_only,
    ..Grammar::PLAIN
};

pub(super) static TYPESCRIPT: Grammar = Grammar {
    words: &[
        (Token::Title, "JSON"),
        (Token::Number, LITERALS),
        (Token::Keyword, words::JS_KEYWORDS),
        (Token::Keyword, words::TS_KEYWORDS),
    ],
    heads: "class function interface namespace",
    ..JAVASCRIPT
};

fn script_only(lexer: &mut Lexer<'_, '_>) -> bool {
    match lexer.frames.last() {
        Some(Frame::Tag) => {
            tag(lexer);
            return true;
        }
        Some(Frame::Children) => {
            children(lexer);
            return true;
        }
        _ => {}
    }
    let at = lexer.scan.at;
    match lexer.scan.byte(at) {
        b'/' if lexer.scan.has(at, "/**") => {
            described(lexer);
            true
        }
        b'/' => lexer.pattern(),
        b'<' if !lexer.value && opens_tag(lexer, at) => {
            open_tag(lexer);
            true
        }
        b'@' | b'#' if lexer.scan.letter(at + 1) => {
            let end = lexer.scan.word_end(at + 1);
            let decorator = lexer.scan.byte(at) == b'@';
            if decorator {
                lexer.scan.take(end, Token::Comment);
            } else if lexer.scan.byte(end) == b'(' {
                // a private function
                lexer.scan.at += 1;
                lexer.name(end, Some(Token::Title));
            } else {
                lexer.name(end, None);
            }
            true
        }
        b'"' | b'\'' if lexer.scan.opens_line(at) => {
            let strict = ["\"use strict\"", "'use strict'"];
            let found = strict.iter().any(|text| lexer.scan.has(at, text));
            if found {
                lexer.scan.take(at + strict[0].len(), Token::Comment);
            }
            found
        }
        _ => name(lexer),
    }
}

/// Names with a `$`, `get` and `set`, and a function kept in a name.
fn name(lexer: &mut Lexer<'_, '_>) -> bool {
    let at = lexer.scan.at;
    let end = lexer.scan.word_with(at, b"$");
    if end == at || lexer.scan.byte(at).is_ascii_digit() {
        return false;
    }
    if end > lexer.scan.word_end(at) {
        let key = lexer.scan.byte(end) == b':' && !lexer.member(at);
        lexer.name(end, key.then_some(Token::Number));
        return true;
    }
    let next = lexer.scan.past_blanks(end);
    let name = lexer.scan.word_with(next, b"$");
    match &lexer.scan.code[at..end] {
        // a value, which nothing colours, also where it is called
        "super" => {
            lexer.name(end, None);
            true
        }
        "get" | "set" if name > next && lexer.scan.byte(name) == b'(' => {
            lexer.scan.take(end, Token::Keyword);
            true
        }
        "const" | "let" | "var" if name > next => {
            if holds_function(lexer, name) {
                lexer.named = Some(next);
            }
            false
        }
        _ => false,
    }
}

/// Whether what follows `at` gives a function: `= (note) =>`.
fn holds_function(lexer: &Lexer<'_, '_>, at: usize) -> bool {
    let scan = &lexer.scan;
    let mut at = scan.past_space(at);
    if scan.byte(at) != b'=' || matches!(scan.byte(at + 1), b'=' | b'>') {
        return false;
    }
    at = scan.past_space(at + 1);
    if scan.has(at, "async") && !scan.byte(at + 5).is_ascii_alphanumeric() {
        at = scan.past_space(at + 5);
    }
    if scan.byte(at) == b'<' {
        at = scan.bracket_end(at).unwrap_or(at);
    }
    if scan.byte(at) != b'(' {
        let end = scan.word_with(at, b"$");
        return end > at && scan.has(scan.past_blanks(end), "=>");
    }
    let Some(end) = scan.bracket_end(at) else {
        return false;
    };
    let next = scan.past_blanks(end);
    if scan.byte(next) != b':' {
        return scan.has(next, "=>");
    }
    // the type of what it gives
    let stop = scan.find(next, b"=;\n");
    scan.has(stop, "=>")
}

/// A comment that describes what follows it, with the types it names.
fn described(lexer: &mut Lexer<'_, '_>) {
    let scan = &mut *lexer.scan;
    let end = scan.after(scan.at + 2, "*/");
    while scan.at < end {
        let word = scan.code[scan.at..end]
            .find('@')
            .map_or(end, |at| scan.at + at);
        let open = scan.past_blanks(scan.word_end(word + 1)).min(end);
        scan.take(open, Token::Comment);
        if word < open && scan.byte(open) == b'{' {
            let close = scan.find(open, b"}\n").min(end);
            scan.take(open + 1, Token::Comment);
            scan.take(close.max(open + 1), Token::Title);
        }
    }
}

/// Whether the `<` at `at` opens a tag and is not one of a type.
fn opens_tag(lexer: &mut Lexer<'_, '_>, at: usize) -> bool {
    let scan = &lexer.scan;
    let end = scan.word_with(at + 1, NAME);
    let next = scan.past_space(end);
    match scan.byte(next) {
        b'>' => {}
        b'/' => return end > at + 1 && scan.byte(next + 1) == b'>',
        b'{' => return next > end,
        _ => {
            let typed = scan.has(next, "extends ") || scan.has(at, "<const ");
            return next > end && scan.letter(next) && !typed;
        }
    }
    // without its closing tag further on, `<Note>value` says what a value is
    let code = scan.code;
    let closing = lexer.closing.get_or_insert_with(|| {
        code.match_indices("</")
            .map(|(at, _)| (&code[at + 2..scan.word_with(at + 2, NAME)], at))
            .collect()
    });
    closing
        .get(&code[at + 1..end])
        .is_some_and(|last| *last > at)
}

fn open_tag(lexer: &mut Lexer<'_, '_>) {
    lexer.scan.at += 1;
    let end = lexer.scan.word_with(lexer.scan.at, NAME);
    lexer.name(end, Some(Token::Title));
    lexer.frames.push(Frame::Tag);
}

/// One thing in a tag: a name, a value or its end.
fn tag(lexer: &mut Lexer<'_, '_>) {
    let at = lexer.scan.at;
    let end = lexer.scan.word_with(at, NAME);
    match lexer.scan.byte(at) {
        b'/' if lexer.scan.byte(at + 1) == b'>' => {
            lexer.scan.at += 2;
            leave(lexer);
        }
        b'>' => {
            lexer.scan.at += 1;
            lexer.frames.pop();
            lexer.frames.push(Frame::Children);
        }
        quote @ (b'"' | b'\'') => {
            let end = lexer.scan.quote_end(at + 1, quote, 0, false);
            lexer.scan.take(end, Token::Text);
        }
        b'{' => brace(lexer),
        _ if end > at => lexer.scan.take(end, Token::Number),
        _ => lexer.scan.skip(),
    }
}

/// Words between two tags, up to the next tag or code.
fn children(lexer: &mut Lexer<'_, '_>) {
    let at = lexer.scan.at;
    match lexer.scan.byte(at) {
        b'{' => brace(lexer),
        b'<' if lexer.scan.byte(at + 1) == b'/' => {
            lexer.scan.at += 2;
            let end = lexer.scan.word_with(at + 2, NAME);
            lexer.scan.take(end, Token::Title);
            lexer.scan.at = lexer.scan.find(end, b">\n");
            if lexer.scan.byte(lexer.scan.at) == b'>' {
                lexer.scan.at += 1;
            }
            leave(lexer);
        }
        b'<' if lexer.scan.letter(at + 1) || lexer.scan.byte(at + 1) == b'>' => open_tag(lexer),
        b'<' => lexer.scan.at += 1,
        b'&' => entity(lexer.scan),
        _ => lexer.scan.at = lexer.scan.find(at, b"{<&"),
    }
}

fn brace(lexer: &mut Lexer<'_, '_>) {
    lexer.scan.at += 1;
    lexer.value = false;
    lexer.frames.push(Frame::Brace);
}

fn leave(lexer: &mut Lexer<'_, '_>) {
    lexer.frames.pop();
    lexer.value = true;
}
