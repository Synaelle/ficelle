// SPDX-License-Identifier: AGPL-3.0-or-later

//! The languages written like C: C, C++, C#, Go, Java, Kotlin, Rust and Swift.

use super::Token;
use super::code::{Block, Grammar, Habit, Lexer, Quote};
use super::scan::listed;
use super::words;

const C_HABITS: &[Habit] = &[
    Habit::Declares,
    Habit::Statements,
    Habit::Suffix,
    Habit::Signed,
];

pub(super) static C: Grammar = Grammar {
    words: &[
        (Token::Title, words::C_TYPES),
        (Token::Number, "NULL false true"),
        (Token::Keyword, words::C_KEYWORDS),
    ],
    lists: &[("enum struct union", b"{;:<>=(),")],
    habits: C_HABITS,
    special: c_only,
    ..Grammar::PLAIN
};

pub(super) static CPP: Grammar = Grammar {
    words: &[
        (Token::Title, words::CPP_TYPES),
        (Token::Number, "NULL false nullopt nullptr true"),
        (Token::Keyword, words::CPP_KEYWORDS),
    ],
    heads: "class enum struct union",
    gap: b'\'',
    habits: &[
        Habit::Declares,
        Habit::Statements,
        Habit::Suffix,
        Habit::Signed,
        Habit::Uses,
    ],
    special: c_only,
    ..Grammar::PLAIN
};

pub(super) static CSHARP: Grammar = Grammar {
    words: &[
        (Token::Number, "default false null true"),
        (Token::Keyword, words::CSHARP_KEYWORDS),
    ],
    heads: "enum struct",
    lists: &[("class interface namespace record", b"{;=(")],
    quotes: &[
        Quote::new("$\"\"\"", "\"\"\"", 0, true, Some(("{", b'}'))),
        Quote::new("\"\"\"", "\"\"\"", 0, true, None),
        Quote::new("$@\"", "\"", b'"', true, Some(("{", b'}'))),
        Quote::new("@$\"", "\"", b'"', true, Some(("{", b'}'))),
        Quote::new("@\"", "\"", b'"', true, None),
        Quote::new("$\"", "\"", b'\\', false, Some(("{", b'}'))),
        Quote::line("\""),
        Quote::line("'"),
    ],
    habits: &[Habit::Declares, Habit::Signed],
    special: csharp_only,
    ..Grammar::PLAIN
};

pub(super) static GO: Grammar = Grammar {
    words: &[
        (Token::Title, words::GO_TYPES),
        (Token::Number, "false iota nil true"),
        (Token::Keyword, words::GO_KEYWORDS),
    ],
    heads: "func type",
    quotes: &[
        Quote::line("\""),
        Quote::line("'"),
        Quote::new("`", "`", 0, true, None),
    ],
    habits: &[Habit::Signed],
    special: go_only,
    ..Grammar::PLAIN
};

pub(super) static JAVA: Grammar = Grammar {
    words: &[
        (Token::Title, words::JAVA_TYPES),
        (Token::Number, "false null true"),
        (Token::Keyword, words::JAVA_KEYWORDS),
    ],
    heads: "class enum extends implements interface new",
    quotes: &[
        Quote::new("\"\"\"", "\"\"\"", b'\\', true, None),
        Quote::line("\""),
        Quote::line("'"),
    ],
    special: java_only,
    ..Grammar::PLAIN
};

pub(super) static KOTLIN: Grammar = Grammar {
    words: &[
        (Token::Number, "false null true"),
        (Token::Keyword, words::KOTLIN_KEYWORDS),
    ],
    heads: "class interface object trait typealias",
    block: Block::Nested,
    quotes: &[
        Quote::new("\"\"\"", "\"\"\"", 0, true, Some(("${", b'}'))),
        Quote::new("\"", "\"", b'\\', false, Some(("${", b'}'))),
        Quote::line("'"),
    ],
    special: kotlin_only,
    ..Grammar::PLAIN
};

pub(super) static RUST: Grammar = Grammar {
    words: &[
        (Token::Title, words::RUST_TYPES),
        (Token::Number, "Err None Ok Some false true"),
        (Token::Keyword, words::RUST_KEYWORDS),
    ],
    heads: "enum fn for impl struct trait type union",
    block: Block::Nested,
    quotes: &[Quote::new("\"", "\"", b'\\', true, None), Quote::line("'")],
    habits: &[Habit::Calls],
    special: rust_only,
    ..Grammar::PLAIN
};

const SWIFT_HOLE: Option<(&str, u8)> = Some(("\\(", b')'));

pub(super) static SWIFT: Grammar = Grammar {
    words: &[
        (Token::Number, "false nil true"),
        (Token::Keyword, words::SWIFT_KEYWORDS),
    ],
    called: words::SWIFT_CALLED,
    heads: "actor class enum extension func macro operator precedencegroup protocol struct",
    members: &["."],
    block: Block::Nested,
    quotes: &[
        Quote::new("##\"\"\"", "\"\"\"##", 0, true, Some(("\\##(", b')'))),
        Quote::new("#\"\"\"", "\"\"\"#", 0, true, Some(("\\#(", b')'))),
        Quote::new("\"\"\"", "\"\"\"", b'\\', true, SWIFT_HOLE),
        Quote::new("##\"", "\"##", 0, false, Some(("\\##(", b')'))),
        Quote::new("#\"", "\"#", 0, false, Some(("\\#(", b')'))),
        Quote::new("\"", "\"", b'\\', false, SWIFT_HOLE),
    ],
    special: swift_only,
    ..Grammar::PLAIN
};

/// Lines for the preprocessor, the letters before a text and `Note::title()`.
fn c_only(lexer: &mut Lexer<'_, '_>) -> bool {
    let at = lexer.scan.at;
    if lexer.scan.byte(at) == b'#' {
        let name = lexer.scan.past_blanks(at + 1);
        if !lexer.scan.letter(name) {
            return false;
        }
        let mut end = lexer.scan.line_end(at);
        // a line that ends with `\` goes on in the next one
        while end < lexer.scan.code.len() && lexer.scan.code[at..end].ends_with('\\') {
            end = lexer.scan.line_end(end + 1);
        }
        lexer.scan.take(end, Token::Comment);
        return true;
    }
    if !lexer.scan.letter(at) {
        return false;
    }
    let word = lexer.next_word();
    let quote = lexer.scan.byte(word.end);
    let prefix = &lexer.scan.code[word.clone()];
    if quote == b'"' && matches!(prefix, "R" | "LR" | "uR" | "UR" | "u8R") {
        let open = lexer.scan.find(word.end + 1, b"( \n");
        let mark = &lexer.scan.code[word.end + 1..open];
        let end = lexer.scan.after(open, &format!("){mark}\""));
        lexer.name(end, Some(Token::Text));
        return true;
    }
    if matches!(quote, b'"' | b'\'') && matches!(prefix, "L" | "U" | "u" | "u8") {
        let end = lexer.scan.quote_end(word.end + 1, quote, b'\\', false);
        lexer.name(end, Some(Token::Text));
        return true;
    }
    if lexer.scan.has(word.end, "::") && lexer.declares() {
        let mut end = word.end;
        // a name is not longer, and each part of it would read the rest again
        while lexer.scan.has(end, "::") && end < word.end + 200 {
            let next = end + 2 + usize::from(lexer.scan.byte(end + 2) == b'~');
            if !lexer.scan.letter(next) {
                return false;
            }
            end = lexer.scan.word_end(next);
        }
        if lexer.scan.byte(lexer.scan.past_space(end)) == b'(' {
            lexer.name(end, Some(Token::Title));
            return true;
        }
    }
    false
}

/// `#region`, `[Attribute]` and `@class`.
fn csharp_only(lexer: &mut Lexer<'_, '_>) -> bool {
    let at = lexer.scan.at;
    match lexer.scan.byte(at) {
        b'#' => {
            let end = lexer.scan.line_end(at);
            lexer.scan.take(end, Token::Comment);
            true
        }
        b'[' if lexer.scan.letter(at + 1) && lexer.scan.opens_line(at) => {
            let end = lexer.scan.bracket_or_line(at);
            let closed = lexer.scan.code[at..end].ends_with(']');
            lexer.scan.at += 1;
            lexer.scan.take(end - usize::from(closed), Token::Comment);
            lexer.scan.at = end;
            true
        }
        b'@' if lexer.scan.letter(at + 1) => {
            let end = lexer.scan.word_end(at + 1);
            lexer.name(end, None);
            true
        }
        _ => false,
    }
}

/// The name of a method, after what it is for: `func (n *Note) Title()`.
fn go_only(lexer: &mut Lexer<'_, '_>) -> bool {
    let word = lexer.next_word();
    if &lexer.scan.code[word.clone()] == "func" {
        let open = lexer.scan.past_blanks(word.end);
        if lexer.scan.byte(open) == b'('
            && let Some(end) = lexer.scan.bracket_end(open)
        {
            let name = lexer.scan.past_blanks(end);
            let end = lexer.scan.word_end(name);
            if lexer.scan.byte(end) == b'(' {
                lexer.named = Some(name);
            }
        }
    }
    false
}

/// Annotations, and a type with the name it is for: `String title = ` or
/// `String title(`.
fn java_only(lexer: &mut Lexer<'_, '_>) -> bool {
    if annotation(lexer) {
        return true;
    }
    let at = lexer.scan.at;
    if lexer.scan.has(at, "non-sealed") {
        lexer.scan.take(at + 10, Token::Keyword);
        return true;
    }
    if !lexer.scan.letter(at) || lexer.named == Some(at) {
        return false;
    }
    let word = lexer.next_word();
    let kind = &lexer.scan.code[word.clone()];
    let access = matches!(kind, "private" | "protected" | "public");
    if lexer.lookup(kind) == Some(Token::Keyword) && !access && !matches!(kind, "void" | "var") {
        return false;
    }
    let mut end = word.end;
    if lexer.scan.byte(end) == b'<' {
        end = lexer.scan.bracket_end(end).unwrap_or(end);
    }
    while lexer.scan.has(end, "[]") {
        end += 2;
    }
    let name = lexer.scan.past_space(end);
    if name == end || !lexer.scan.letter(name) {
        return false;
    }
    let mut end = lexer.scan.word_end(name);
    let record = kind == "record" && matches!(lexer.scan.byte(end), b'(' | b'<');
    while lexer.scan.has(end, "[]") {
        end += 2;
    }
    let next = lexer.scan.past_space(end);
    let method = lexer.scan.byte(next) == b'(';
    let given = lexer.scan.byte(next) == b'=' && lexer.scan.byte(next + 1) != b'=';
    if !(record || method || given) {
        return false;
    }
    if !given {
        lexer.named = Some(name);
    }
    if access {
        return false;
    }
    let token = if record { Token::Keyword } else { Token::Title };
    lexer.name(word.end, Some(token));
    true
}

/// Annotations, labels, and functions with the types of what they take.
fn kotlin_only(lexer: &mut Lexer<'_, '_>) -> bool {
    if annotation(lexer) {
        return true;
    }
    let at = lexer.scan.at;
    if !lexer.scan.letter(at) {
        return false;
    }
    let word = lexer.next_word();
    match &lexer.scan.code[word.clone()] {
        "fun" => {
            lexer.scan.take(word.end, Token::Keyword);
            let mut end = lexer.scan.past_blanks(word.end);
            if lexer.scan.byte(end) == b'<'
                && let Some(close) = lexer.scan.bracket_end(end)
            {
                lexer.scan.at = end;
                lexer.scan.take(close, Token::Title);
                end = close;
            }
            let open = lexer.scan.near(end, b"(\n");
            if lexer.scan.byte(open) == b'(' {
                // the last name before it, after what the function is for
                let before = lexer.scan.code[end..open].trim_end();
                let name = before.rfind(['.', ' ']).map_or(0, |dot| dot + 1);
                lexer.named = Some(end + name);
                lexer.typed = Some((lexer.parens + 1, false));
            }
            true
        }
        "break" | "continue" | "return" | "this" if lexer.scan.byte(word.end) == b'@' => {
            lexer.scan.take(word.end, Token::Keyword);
            let end = lexer.scan.word_end(word.end + 1);
            lexer.scan.take(end, Token::Number);
            true
        }
        _ if lexer.scan.byte(word.end) == b'@' => {
            lexer.scan.take(word.end + 1, Token::Number);
            true
        }
        _ => false,
    }
}

/// `@Name` with its values.
fn annotation(lexer: &mut Lexer<'_, '_>) -> bool {
    let at = lexer.scan.at;
    if lexer.scan.byte(at) != b'@' || !lexer.scan.letter(at + 1) {
        return false;
    }
    let mut end = lexer.scan.word_with(at + 1, b":");
    if lexer.scan.byte(end) == b'(' {
        end = lexer.scan.bracket_or_line(end);
    }
    lexer.scan.take(end, Token::Comment);
    true
}

/// Attributes, lifetimes, raw texts and macros.
fn rust_only(lexer: &mut Lexer<'_, '_>) -> bool {
    let at = lexer.scan.at;
    match lexer.scan.byte(at) {
        b'#' if lexer.scan.has(at, "#[") || lexer.scan.has(at, "#![") => {
            let open = lexer.scan.find(at, b"[");
            let end = lexer.scan.bracket_or_line(open);
            lexer.scan.take(end, Token::Comment);
            return true;
        }
        b'\'' => {
            let end = lexer.scan.word_end(at + 1);
            if lexer.scan.letter(at + 1) && lexer.scan.byte(end) != b'\'' {
                lexer.name(end, Some(Token::Number));
                return true;
            }
            return false;
        }
        _ if !lexer.scan.letter(at) => return false,
        _ => {}
    }
    let word = lexer.next_word();
    let next = lexer.scan.byte(word.end);
    match &lexer.scan.code[word.clone()] {
        "r" | "br" | "cr" if matches!(next, b'"' | b'#') => {
            let quote = lexer.scan.over(word.end, |byte| byte == b'#');
            if lexer.scan.byte(quote) == b'"' {
                let close = format!("\"{}", &lexer.scan.code[word.end..quote]);
                let end = lexer.scan.after(quote + 1, &close);
                lexer.name(end, Some(Token::Text));
            } else {
                // `r#type` is a name
                let end = lexer.scan.word_end(quote);
                lexer.name(end, None);
            }
            true
        }
        "b" | "c" if matches!(next, b'"' | b'\'') => {
            let end = lexer
                .scan
                .quote_end(word.end + 1, next, b'\\', next == b'"');
            lexer.name(end, Some(Token::Text));
            true
        }
        "for" | "let" => {
            // the name of a value, not the type `for` has in an `impl`
            let mut name = lexer.scan.past_blanks(word.end);
            if lexer.scan.has(name, "mut ") {
                name = lexer.scan.past_blanks(name + 4);
            }
            let end = lexer.scan.word_end(name);
            let value = lexer.scan.byte(word.start) == b'l'
                || lexer.scan.has(lexer.scan.past_blanks(end), "in ");
            if !value || !lexer.scan.letter(name) || lexer.scan.byte(end) == b'(' {
                return false;
            }
            lexer.scan.take(word.end, Token::Keyword);
            if name > word.end + 4 {
                lexer.scan.take(name, Token::Keyword);
            }
            lexer.scan.at = name;
            lexer.name(end, None);
            true
        }
        _ if next == b'!' && lexer.scan.byte(word.end + 1) != b'=' => {
            let name = &lexer.scan.code[word.start..=word.end];
            let known = listed(words::RUST_KEYWORDS, name, false);
            lexer.name(word.end + 1, known.then_some(Token::Keyword));
            true
        }
        _ => false,
    }
}

/// Attributes, `#if`, the names of what a function takes, and types.
fn swift_only(lexer: &mut Lexer<'_, '_>) -> bool {
    let at = lexer.scan.at;
    let first = lexer.scan.byte(at);
    if lexer.pattern() {
        return true;
    }
    if matches!(first, b'@' | b'#') && lexer.scan.letter(at + 1) {
        let end = lexer.scan.word_end(at + 1);
        let known = listed(
            words::SWIFT_ATTRIBUTES,
            &lexer.scan.code[at + 1..end],
            false,
        );
        if known || listed(words::SWIFT_KEYWORDS, &lexer.scan.code[at..end], false) {
            lexer.scan.take(end, Token::Keyword);
        } else if first == b'@' {
            lexer.scan.take(end, Token::Comment);
        } else {
            lexer.scan.at = end;
        }
        return true;
    }
    if !lexer.scan.letter(at) {
        return false;
    }
    let word = lexer.next_word();
    let next = lexer.scan.byte(word.end);
    let text = &lexer.scan.code[word.clone()];
    let member = lexer.member(at);
    if member && matches!(text, "init" | "self" | "Type" | "Protocol") || text == "_" {
        lexer.name(word.end, Some(Token::Keyword));
    } else if member && lexer.lookup(text).is_some() {
        lexer.name(word.end, None);
    } else if text == "import" {
        lexer.scan.take(word.end, Token::Keyword);
        lexer.scan.at = lexer.scan.find(word.end, b"\n/;");
    } else if matches!(text, "try" | "as" | "init") && matches!(next, b'?' | b'!') {
        lexer.scan.take(word.end + 1, Token::Keyword);
        lexer.value = false;
    } else if lexer.parens > 0 && text != "default" && label(lexer, word.end) {
        lexer.name(word.end, None);
    } else if first.is_ascii_uppercase() && lexer.lookup(text).is_none() {
        lexer.name(word.end, Some(Token::Title));
    } else {
        return false;
    }
    true
}

/// Whether the word that ends at `to` is what a value is called: `at:`, or
/// the first word of `at place:`.
fn label(lexer: &Lexer<'_, '_>, to: usize) -> bool {
    let next = lexer.scan.past_blanks(to);
    lexer.scan.byte(next) == b':'
        || (next > to
            && lexer.scan.letter(next)
            && lexer
                .scan
                .byte(lexer.scan.past_blanks(lexer.scan.word_end(next)))
                == b':')
}
