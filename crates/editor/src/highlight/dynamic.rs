// SPDX-License-Identifier: AGPL-3.0-or-later

//! Lua, PHP, Python, Ruby and SQL.

use super::Token;
use super::code::{Block, Grammar, Habit, Lexer, Quote, colour};
use super::words;

pub(super) static LUA: Grammar = Grammar {
    words: &[
        (Token::Number, "false nil true"),
        (Token::Keyword, words::LUA_KEYWORDS),
    ],
    comments: &["--"],
    block: Block::None,
    habits: &[Habit::Signed],
    special: lua_only,
    ..Grammar::PLAIN
};

pub(super) static PHP: Grammar = Grammar {
    words: &[
        (Token::Number, "FALSE NULL TRUE false null true"),
        (Token::Keyword, words::PHP_KEYWORDS),
    ],
    lists: &[
        ("class enum interface trait", b"{("),
        ("namespace use", b";{("),
    ],
    members: &["->"],
    comments: &["//", "#"],
    quotes: &[
        Quote::new("\"", "\"", b'\\', true, Some(("{$", b'}'))),
        Quote::new("'", "'", b'\\', true, None),
    ],
    habits: &[Habit::Calls, Habit::Classes],
    special: php_only,
    ..Grammar::PLAIN
};

pub(super) static PYTHON: Grammar = Grammar {
    words: &[
        (Token::Title, words::PYTHON_TYPES),
        (
            Token::Number,
            "Ellipsis False None NotImplemented True __debug__",
        ),
        (Token::Keyword, words::PYTHON_KEYWORDS),
    ],
    heads: "class def",
    comments: &["#"],
    block: Block::None,
    quotes: &[
        Quote::new("\"\"\"", "\"\"\"", b'\\', true, None),
        Quote::new("'''", "'''", b'\\', true, None),
        Quote::line("\""),
        Quote::line("'"),
    ],
    special: python_only,
    ..Grammar::PLAIN
};

/// The texts of Python with an `f` before them.
const FORMATS: &[Quote] = &[
    Quote::new("\"\"\"", "\"\"\"", b'\\', true, Some(("{", b'}'))),
    Quote::new("'''", "'''", b'\\', true, Some(("{", b'}'))),
    Quote::new("\"", "\"", b'\\', false, Some(("{", b'}'))),
    Quote::new("'", "'", b'\\', false, Some(("{", b'}'))),
];

pub(super) static RUBY: Grammar = Grammar {
    words: &[
        (
            Token::Number,
            "__ENCODING__ __FILE__ __LINE__ false nil true",
        ),
        (Token::Keyword, words::RUBY_KEYWORDS),
    ],
    comments: &["#"],
    block: Block::None,
    quotes: &[
        Quote::new("\"", "\"", b'\\', true, Some(("#{", b'}'))),
        Quote::new("'", "'", b'\\', true, None),
        Quote::new("`", "`", b'\\', true, Some(("#{", b'}'))),
    ],
    habits: &[Habit::Classes, Habit::Constants],
    special: ruby_only,
    ..Grammar::PLAIN
};

pub(super) static SQL: Grammar = Grammar {
    words: &[
        (Token::Title, words::SQL_TYPES),
        (Token::Number, "false true unknown"),
        (Token::Keyword, words::SQL_KEYWORDS),
    ],
    called: words::SQL_CALLED,
    members: &["."],
    comments: &["--"],
    quotes: &[Quote::new("'", "'", b'\'', true, None)],
    habits: &[Habit::Loose, Habit::Signed],
    special: sql_only,
    ..Grammar::PLAIN
};

/// Texts and comments in long brackets, and the whole name of a function.
fn lua_only(lexer: &mut Lexer<'_, '_>) -> bool {
    let at = lexer.scan.at;
    let comment = lexer.scan.has(at, "--");
    let open = if comment { at + 2 } else { at };
    if lexer.scan.byte(open) == b'[' {
        let end = lexer.scan.over(open + 1, |byte| byte == b'=');
        if lexer.scan.byte(end) != b'[' {
            return false;
        }
        let close = format!("]{}]", &lexer.scan.code[open + 1..end]);
        let end = lexer.scan.after(end, &close);
        let token = if comment { Token::Comment } else { Token::Text };
        lexer.name(end, Some(token));
        return true;
    }
    let word = lexer.next_word();
    if &lexer.scan.code[word.clone()] != "function" {
        return false;
    }
    lexer.scan.take(word.end, Token::Keyword);
    lexer.scan.at = lexer.scan.past_blanks(word.end);
    let end = lexer.scan.word_with(lexer.scan.at, b".:");
    lexer.name(end, Some(Token::Title));
    true
}

/// The marks around the code, variables, constants and long texts.
fn php_only(lexer: &mut Lexer<'_, '_>) -> bool {
    let at = lexer.scan.at;
    match lexer.scan.byte(at) {
        b'<' if lexer.scan.has(at, "<?") => {
            let end = lexer.scan.word_with(at + 2, b"=");
            lexer.scan.take(end, Token::Comment);
            return true;
        }
        b'?' if lexer.scan.has(at, "?>") => {
            lexer.scan.take(at + 2, Token::Comment);
            return true;
        }
        b'<' if lexer.scan.has(at, "<<<") => {
            let mut name = lexer.scan.past_blanks(at + 3);
            name += usize::from(matches!(lexer.scan.byte(name), b'\'' | b'"'));
            let end = lexer.scan.word_end(name);
            if end == name {
                return false;
            }
            here_text(lexer, name, end);
            return true;
        }
        b'#' if lexer.scan.byte(at + 1) == b'[' => {
            let name = lexer.scan.word_with(at + 2, b"\\");
            let end = lexer.scan.bracket_end(at + 1);
            lexer.scan.take(name, Token::Comment);
            if let Some(end) = end {
                lexer.scan.within(end - 1, |scan| colour(scan, &PHP));
                lexer.scan.take(end, Token::Comment);
            }
            return true;
        }
        b'$' => {
            let end = lexer.scan.word_with(at + 1, b"$");
            lexer.name(end, None);
            return true;
        }
        _ if !lexer.scan.letter(at) => return false,
        _ => {}
    }
    let word = lexer.next_word();
    let text = &lexer.scan.code[word.clone()];
    if lexer.scan.code[..at].ends_with("::") {
        let token = if lexer.called(word.end) {
            Some(Token::Title)
        } else {
            (text != "class").then_some(Token::Number)
        };
        lexer.name(word.end, token);
        return true;
    }
    let named = lexer.scan.byte(word.end) == b':' && lexer.scan.byte(word.end + 1) != b':';
    if named && lexer.parens > 0 {
        lexer.name(word.end, Some(Token::Number));
        return true;
    }
    if text == "const" {
        lexer.scan.take(word.end, Token::Keyword);
        lexer.scan.at = lexer.scan.past_blanks(word.end);
        let name = lexer.next_word();
        if lexer.scan.byte(lexer.scan.past_blanks(name.end)) == b'=' {
            lexer.name(name.end, Some(Token::Number));
        }
        return true;
    }
    false
}

/// A text that goes on until the line with its name again, which is between
/// `name` and `end`. One that is not closed takes what is left.
fn here_text(lexer: &mut Lexer<'_, '_>, name: usize, end: usize) {
    let scan = &lexer.scan;
    let mark = &scan.code[name..end];
    let mut line = scan.line_end(end);
    let close = loop {
        if line >= scan.code.len() {
            break scan.code.len();
        }
        let start = scan.past_blanks(line + 1);
        let stop = scan.word_end(start);
        if &scan.code[start..stop] == mark {
            break stop;
        }
        line = scan.line_end(line + 1);
    };
    lexer.name(close, Some(Token::Text));
}

/// Decorators, the letters before a text and what a class is made from.
fn python_only(lexer: &mut Lexer<'_, '_>) -> bool {
    let at = lexer.scan.at;
    let scan = &lexer.scan;
    match scan.byte(at) {
        b'@' if scan.letter(at + 1) && scan.opens_line(at) => {
            let mut end = scan.word_with(at + 1, b".");
            if scan.byte(end) == b'(' {
                end = scan.bracket_or_line(end);
            }
            lexer.scan.take(end, Token::Comment);
            return true;
        }
        b'>' | b'.' if (scan.has(at, ">>> ") || scan.has(at, "... ")) && scan.opens_line(at) => {
            lexer.scan.take(at + 3, Token::Comment);
            return true;
        }
        _ if !scan.letter(at) => return false,
        _ => {}
    }
    let word = lexer.next_word();
    let text = &lexer.scan.code[word.clone()];
    if text == "class" {
        let name = lexer.scan.past_blanks(word.end);
        let open = lexer.scan.word_end(name);
        let base = lexer.scan.past_blanks(open + 1);
        let end = lexer.scan.word_end(base);
        if lexer.scan.byte(open) == b'(' && lexer.scan.byte(end) == b')' {
            lexer.named = Some(base);
        }
        return false;
    }
    let letters = b"bBfFrRtTuU";
    if text.len() > 2 || !text.bytes().all(|byte| letters.contains(&byte)) {
        return false;
    }
    let formats = text.contains(['f', 'F', 't', 'T']);
    let quotes = if formats { FORMATS } else { PYTHON.quotes };
    let Some(quote) = quotes.iter().find(|q| lexer.scan.has(word.end, q.open)) else {
        return false;
    };
    lexer.text(word.end + quote.open.len(), quote);
    true
}

/// Symbols, methods, patterns and the many ways to write a text.
fn ruby_only(lexer: &mut Lexer<'_, '_>) -> bool {
    let at = lexer.scan.at;
    let next = lexer.scan.byte(at + 1);
    let starts = at == 0 || lexer.scan.byte(at - 1) == b'\n';
    match lexer.scan.byte(at) {
        b'=' if starts && lexer.scan.has(at, "=begin") => {
            let end = lexer.scan.after(at, "\n=end");
            lexer.scan.take(end, Token::Comment);
            return true;
        }
        b'_' if starts && lexer.scan.has(at, "__END__") => {
            lexer.scan.take(lexer.scan.code.len(), Token::Comment);
            return true;
        }
        b':' if next == b':' => {
            lexer.scan.at += 2;
            return true;
        }
        b':' if next == b'"' || next == b'\'' => {
            let end = lexer.scan.quote_end(at + 2, next, b'\\', true);
            lexer.name(end, Some(Token::Number));
            return true;
        }
        b':' if lexer.scan.letter(at + 1) => {
            let end = method_end(lexer, at + 1);
            lexer.name(end, Some(Token::Number));
            return true;
        }
        b'@' | b'$' => {
            let end = lexer.scan.word_with(at + 1, b"@");
            lexer.name(end.max(at + 1), None);
            return true;
        }
        b'?' if !lexer.value && next.is_ascii_graphic() => {
            let end = at + 2 + usize::from(next == b'\\' && lexer.scan.byte(at + 2).is_ascii());
            lexer.name(end.min(lexer.scan.code.len()), Some(Token::Text));
            return true;
        }
        b'/' => return lexer.pattern(),
        b'%' => return percent(lexer),
        b'<' if next == b'<' => {
            let mut name = at + 2 + usize::from(matches!(lexer.scan.byte(at + 2), b'~' | b'-'));
            let quoted = matches!(lexer.scan.byte(name), b'\'' | b'"');
            let marked = name > at + 2 || quoted || !lexer.value;
            name += usize::from(quoted);
            let end = lexer.scan.word_end(name);
            if !marked || !lexer.scan.byte(name).is_ascii_uppercase() {
                return false;
            }
            here_text(lexer, name, end);
            return true;
        }
        _ if !lexer.scan.letter(at) => return false,
        _ => {}
    }
    let word = lexer.next_word();
    if &lexer.scan.code[word.clone()] == "def" {
        lexer.scan.take(word.end, Token::Keyword);
        method_name(lexer);
        return true;
    }
    let end = method_end(lexer, at);
    if lexer.scan.byte(end) == b':' && lexer.scan.byte(end + 1) != b':' {
        lexer.name(end + 1, Some(Token::Number));
        return true;
    }
    if end > word.end {
        // `defined?` is a keyword, `nil?` a method
        let token = lexer.lookup(&lexer.scan.code[word]);
        lexer.name(end, token.filter(|token| *token == Token::Keyword));
        return true;
    }
    false
}

/// Where the name of a method ends, its `?` or `!` included.
fn method_end(lexer: &Lexer<'_, '_>, from: usize) -> usize {
    let end = lexer.scan.word_end(from);
    let sign = matches!(lexer.scan.byte(end), b'?' | b'!') && lexer.scan.byte(end + 1) != b'=';
    end + usize::from(sign)
}

/// The name after `def`: `title`, `self.title`, `title=` or a sign.
fn method_name(lexer: &mut Lexer<'_, '_>) {
    let mut at = lexer.scan.past_blanks(lexer.scan.at);
    let owner = lexer.scan.word_end(at);
    if lexer.scan.byte(owner) == b'.' {
        at = owner + 1;
    }
    let mut end = method_end(lexer, at);
    if end == at {
        end = lexer
            .scan
            .over(at, |byte| b"+-*/%<=>!~^&|[]".contains(&byte));
    } else if lexer.scan.byte(end) == b'=' && lexer.scan.byte(end + 1) == b'(' {
        end += 1;
    }
    lexer.scan.at = at;
    lexer.name(end, Some(Token::Title));
}

/// `%w[a b]` and the texts like it.
fn percent(lexer: &mut Lexer<'_, '_>) -> bool {
    let at = lexer.scan.at;
    let kind = lexer.scan.byte(at + 1);
    let lettered = b"qQwWiIrx".contains(&kind);
    let open = at + 1 + usize::from(lettered);
    let sign = lexer.scan.byte(open);
    if !sign.is_ascii_punctuation() || (lexer.value && !lettered) {
        return false;
    }
    let close = match sign {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        other => other,
    };
    let end = lexer.scan.quote_end(open + 1, close, b'\\', true);
    lexer.name(end, Some(Token::Text));
    true
}

/// Names in quotes, or after the name of a table.
fn sql_only(lexer: &mut Lexer<'_, '_>) -> bool {
    let at = lexer.scan.at;
    match lexer.scan.byte(at) {
        quote @ (b'"' | b'`') => {
            let end = lexer.scan.quote_end(at + 1, quote, 0, false);
            lexer.name(end, None);
            true
        }
        b'@' | b':' if lexer.scan.letter(at + 1) => {
            let end = lexer.scan.word_end(at + 1);
            lexer.name(end, None);
            true
        }
        _ if !lexer.scan.letter(at) => false,
        _ => {
            let word = lexer.next_word();
            if lexer.scan.byte(word.end) == b'.' {
                lexer.name(word.end, None);
                return true;
            }
            let text = &lexer.scan.code[word.clone()];
            let primary = ["primary", "foreign"];
            if primary.iter().any(|first| text.eq_ignore_ascii_case(first)) {
                let key = lexer.scan.past_space(word.end);
                let end = lexer.scan.word_end(key);
                if lexer.scan.code[key..end].eq_ignore_ascii_case("key") {
                    lexer.scan.take(end, Token::Keyword);
                    return true;
                }
            }
            false
        }
    }
}
