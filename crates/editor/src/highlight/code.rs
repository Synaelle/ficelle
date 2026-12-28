// SPDX-License-Identifier: AGPL-3.0-or-later

//! The reader shared by the programming languages: words, texts in quotes,
//! numbers and comments, from the table of each language. What only one of
//! them has is in its own `special`.

use std::collections::HashMap;
use std::ops::Range;

use super::Token;
use super::scan::{Scan, listed};

/// How many texts can be inside of each other (`"${"${x}"}"`). Deeper ones
/// are read as one text, as each takes room on the stack.
const DEEPEST: u8 = 8;

/// A habit a language has or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Habit {
    /// Capitals do not matter in its words.
    Loose,
    /// Any name before a `(` is coloured as a function.
    Calls,
    /// It is coloured as a keyword.
    Uses,
    /// So is a name between a type and a `(`.
    Declares,
    /// Only between functions: `Type name(value)` can be a variable there.
    Statements,
    /// Names like `Note` are types.
    Classes,
    /// Names like `MAX_SIZE` are constants.
    Constants,
    /// `name:` is a key.
    Keys,
    /// `size_t` is a type.
    Suffix,
    /// A `-` before a number is part of it.
    Signed,
}

/// The comments that end with a sign and not with the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Block {
    None,
    /// `/* */`
    Flat,
    /// The same, one can be in another.
    Nested,
}

/// One way to write a text in quotes.
pub(super) struct Quote {
    pub open: &'static str,
    pub close: &'static str,
    /// The sign that takes its meaning from the next one, 0 for none.
    pub escape: u8,
    /// It can go on over several lines.
    pub lines: bool,
    /// What opens code inside of it, and the sign that closes it.
    pub hole: Option<(&'static str, u8)>,
}

impl Quote {
    /// A text on one line, with `\` before a sign that must stay as it is.
    pub const fn line(sign: &'static str) -> Self {
        Self::new(sign, sign, b'\\', false, None)
    }

    pub const fn new(
        open: &'static str,
        close: &'static str,
        escape: u8,
        lines: bool,
        hole: Option<(&'static str, u8)>,
    ) -> Self {
        Self {
            open,
            close,
            escape,
            lines,
            hole,
        }
    }
}

/// What the reader needs to know of a language.
pub(super) struct Grammar {
    /// Words with a colour, the first list with a word wins.
    pub words: &'static [(Token, &'static str)],
    /// Words coloured only before a `(`.
    pub called: &'static str,
    /// Words a name follows (`class`), which gets a colour.
    pub heads: &'static str,
    /// The same, for every name until one of the signs.
    pub lists: &'static [(&'static str, &'static [u8])],
    /// Signs before the name of a member: a word there is no keyword.
    pub members: &'static [&'static str],
    /// What starts a comment that ends with its line.
    pub comments: &'static [&'static str],
    pub block: Block,
    /// The longest `open` first.
    pub quotes: &'static [Quote],
    /// What can stand between two digits.
    pub gap: u8,
    pub habits: &'static [Habit],
    /// Reads what only this language has, true when it did.
    pub special: fn(&mut Lexer<'_, '_>) -> bool,
}

impl Grammar {
    /// A language with nothing, for the others to start from.
    pub const PLAIN: Self = Self {
        words: &[],
        called: "",
        heads: "",
        lists: &[],
        members: &[],
        comments: &["//"],
        block: Block::Flat,
        quotes: &[Quote::line("\""), Quote::line("'")],
        gap: b'_',
        habits: &[],
        special: |_| false,
    };
}

/// The names that get a colour because of a word before them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Naming {
    None,
    Next,
    Until(&'static [u8]),
}

/// What the reader is inside of, in markup written in code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Frame {
    /// `{ }`
    Brace,
    /// `<tag >`
    Tag,
    /// What a tag holds.
    Children,
}

pub(super) struct Lexer<'s, 'a> {
    /// Where each closing tag of the code is last, once one was looked for.
    pub closing: Option<HashMap<&'a str, usize>>,
    pub scan: &'s mut Scan<'a>,
    pub grammar: &'static Grammar,
    /// A value ended here: a `/` divides and a `<` compares.
    pub value: bool,
    /// How many `(` are open.
    pub parens: usize,
    /// Where a name found further on starts.
    pub named: Option<usize>,
    /// The `(` whose names have types after a `:`, and whether one is next.
    pub typed: Option<(usize, bool)>,
    pub frames: Vec<Frame>,
    /// No pattern starts before here.
    pub barren: usize,
    naming: Naming,
    /// Only words that can be a type came since the last sign.
    types: bool,
    /// How many `<` are open after a type.
    angles: usize,
    /// A value is being given or made, nothing is declared.
    giving: bool,
}

/// Colours the code in the language of `grammar`.
pub(super) fn colour(scan: &mut Scan<'_>, grammar: &'static Grammar) {
    let mut lexer = Lexer {
        closing: None,
        scan,
        grammar,
        value: false,
        parens: 0,
        named: None,
        typed: None,
        frames: Vec::new(),
        barren: 0,
        naming: Naming::None,
        types: false,
        angles: 0,
        giving: false,
    };
    if lexer.scan.at == 0 && lexer.scan.has(0, "#!/") {
        let end = lexer.scan.line_end(0);
        lexer.scan.take(end, Token::Comment);
    }
    while !lexer.scan.done() {
        let from = lexer.scan.at;
        lexer.step();
        // whatever is written, the reading goes on
        if lexer.scan.at <= from {
            lexer.scan.at = from;
            lexer.scan.skip();
        }
    }
}

impl Lexer<'_, '_> {
    pub fn has(&self, habit: Habit) -> bool {
        self.grammar.habits.contains(&habit)
    }

    /// The colour of `word` from the lists.
    pub fn lookup(&self, word: &str) -> Option<Token> {
        let loose = self.has(Habit::Loose);
        self.grammar
            .words
            .iter()
            .find(|(_, words)| listed(words, word, loose))
            .map(|(token, _)| *token)
    }

    /// The word at the reading place.
    pub fn next_word(&self) -> Range<usize> {
        self.scan.at..self.scan.word_end(self.scan.at)
    }

    /// Takes a word as a name, with or without a colour, and not as what the
    /// lists say.
    pub fn name(&mut self, to: usize, token: Option<Token>) {
        if let Some(token) = token {
            self.scan.paint(self.scan.at, to, token);
        }
        self.scan.at = to;
        self.value = true;
        self.naming = Naming::None;
        self.types = false;
    }

    /// Whether a `(` follows `from`, after the types of a call if there are.
    pub fn called(&self, from: usize) -> bool {
        let next = self.scan.past_space(from);
        if self.scan.byte(next) == b'(' {
            return true;
        }
        self.has(Habit::Declares)
            && self.scan.byte(next) == b'<'
            && self
                .scan
                .bracket_end(next)
                .is_some_and(|end| self.scan.byte(self.scan.past_space(end)) == b'(')
    }

    /// Whether the word at `from` is a member of what is before it.
    pub fn member(&self, from: usize) -> bool {
        let before = &self.scan.code[..from];
        !before.ends_with("..") && self.grammar.members.iter().any(|m| before.ends_with(m))
    }

    /// Colours a pattern between two `/`, where a value can start.
    pub fn pattern(&mut self) -> bool {
        let from = self.scan.at;
        if self.value
            || from < self.barren
            || self.scan.byte(from) != b'/'
            || matches!(self.scan.byte(from + 1), b'/' | b'*')
        {
            return false;
        }
        let mut at = from + 1;
        let mut set = false;
        loop {
            match self.scan.byte(at) {
                b'/' if !set => break,
                b'[' => set = true,
                b']' => set = false,
                b'\\' => at += 1,
                _ => {}
            }
            if at >= self.scan.code.len() || self.scan.byte(at) == b'\n' {
                // the line has none, it is not read again for each `/` in it
                self.barren = at;
                return false;
            }
            at += 1;
        }
        let end = self.scan.word_end(at + 1);
        self.name(end, Some(Token::Text));
        true
    }

    fn step(&mut self) {
        let at = self.scan.at;
        let byte = self.scan.byte(at);
        if byte.is_ascii_whitespace() && self.frames.last() != Some(&Frame::Children) {
            self.scan.at = self.scan.past_space(at);
        } else if (self.grammar.special)(self) {
            // read already
        } else if self.scan.letter(at) {
            self.word();
        } else if byte.is_ascii_digit()
            || (matches!(byte, b'.' | b'-') && self.scan.byte(at + 1).is_ascii_digit())
        {
            self.number(byte);
        } else if !self.comment() && !self.quoted() {
            self.sign(byte);
        }
    }

    fn comment(&mut self) -> bool {
        let at = self.scan.at;
        if self.grammar.comments.iter().any(|c| self.scan.has(at, c)) {
            let end = self.scan.line_end(at);
            self.scan.take(end, Token::Comment);
            return true;
        }
        if self.grammar.block == Block::None || !self.scan.has(at, "/*") {
            return false;
        }
        let mut end = at + 2;
        let mut open = 1;
        while open > 0 && end < self.scan.code.len() {
            end = self.scan.find(end, b"*/");
            if self.scan.has(end, "*/") {
                open -= 1;
                end += 2;
            } else if self.grammar.block == Block::Nested && self.scan.has(end, "/*") {
                open += 1;
                end += 2;
            } else {
                end = (end + 1).min(self.scan.code.len());
            }
        }
        self.scan.take(end, Token::Comment);
        true
    }

    fn quoted(&mut self) -> bool {
        let at = self.scan.at;
        let quotes = self.grammar.quotes;
        let Some(quote) = quotes.iter().find(|quote| self.scan.has(at, quote.open)) else {
            return false;
        };
        self.text(at + quote.open.len(), quote);
        true
    }

    /// Colours a text in quotes whose words start at `inner`.
    pub fn text(&mut self, inner: usize, quote: &Quote) {
        self.text_in(inner, quote, 0);
        self.value = true;
        self.naming = Naming::None;
        self.types = false;
    }

    fn text_in(&mut self, inner: usize, quote: &Quote, depth: u8) {
        self.scan.take(inner, Token::Text);
        let close = quote.close.as_bytes()[0];
        let open = quote.hole.map_or(0, |(open, _)| open.as_bytes()[0]);
        let signs = [close, quote.escape, open, b'\n'];
        while !self.scan.done() {
            let next = self.scan.find(self.scan.at, &signs);
            self.scan.take(next, Token::Text);
            if self.scan.done() {
                return;
            }
            let at = self.scan.at;
            let byte = self.scan.byte(at);
            // the closing sign written twice is the sign itself
            if byte == quote.escape && byte == close && self.scan.byte(at + 1) == close {
                self.scan.take(at + 2, Token::Text);
                continue;
            }
            if byte == close && self.scan.has(at, quote.close) {
                self.scan.take(at + quote.close.len(), Token::Text);
                return;
            }
            if byte == b'\n' && !quote.lines {
                return;
            }
            if let Some((open, shut)) = quote.hole
                && depth < DEEPEST
                && self.scan.has(at, open)
            {
                // `{{` is a brace and no code
                if open == "{" && self.scan.has(at, "{{") {
                    self.scan.take(at + 2, Token::Text);
                } else {
                    self.scan.take(at + open.len(), Token::Text);
                    self.hole(shut, quote.lines, depth + 1);
                }
                continue;
            }
            self.scan.skip();
            if byte == quote.escape
                && !self.scan.done()
                && (quote.lines || self.scan.byte(at + 1) != b'\n')
            {
                self.scan.skip();
            }
            self.scan.paint(at, self.scan.at, Token::Text);
        }
    }

    /// Colours the code in a text, up to the sign that closes it: as the
    /// text, except for its numbers and types.
    fn hole(&mut self, close: u8, lines: bool, depth: u8) {
        let open = if close == b')' { b'(' } else { b'{' };
        let mut inside = 1;
        let quotes = self.grammar.quotes;
        while !self.scan.done() {
            let at = self.scan.at;
            let byte = self.scan.byte(at);
            if byte == b'\n' && !lines {
                return;
            }
            if self.scan.letter(at) {
                let end = self.scan.word_end(at);
                let token = self
                    .lookup(&self.scan.code[at..end])
                    .filter(|token| matches!(token, Token::Number | Token::Title));
                self.scan.take(end, token.unwrap_or(Token::Text));
            } else if byte.is_ascii_digit() {
                let end = self.scan.number_end(at, self.grammar.gap);
                self.scan.take(end, Token::Number);
            } else if let Some(quote) = quotes.iter().find(|quote| self.scan.has(at, quote.open)) {
                self.text_in(at + quote.open.len(), quote, depth);
            } else {
                self.scan.skip();
                self.scan.paint(at, self.scan.at, Token::Text);
                if byte == open {
                    inside += 1;
                } else if byte == close {
                    inside -= 1;
                    if inside == 0 {
                        return;
                    }
                }
            }
        }
    }

    fn number(&mut self, first: u8) {
        let at = self.scan.at;
        let signed = first == b'-';
        if signed && !self.has(Habit::Signed) {
            self.sign(first);
            return;
        }
        let end = self
            .scan
            .number_end(at + usize::from(signed), self.grammar.gap);
        self.name(end, Some(Token::Number));
    }

    fn word(&mut self) {
        let Range { start, end } = self.next_word();
        let word = &self.scan.code[start..end];
        let token = self.token(word, start, end);
        if let Some(token) = token {
            self.scan.paint(start, end, token);
        }
        self.scan.at = end;
        self.value = token != Some(Token::Keyword);
        self.types = !matches!(word, "return" | "new" | "throw" | "else" | "await");
        self.giving |= !self.types;
    }

    fn token(&mut self, word: &str, from: usize, to: usize) -> Option<Token> {
        if self.named == Some(from) {
            return Some(Token::Title);
        }
        let member = self.member(from);
        let known = if member { None } else { self.lookup(word) };
        let loose = self.has(Habit::Loose);
        if known == Some(Token::Keyword) {
            if let Some((_, stops)) = self
                .grammar
                .lists
                .iter()
                .find(|(words, _)| listed(words, word, loose))
            {
                // what a function takes only says its type, `struct note *note`
                if !self.has(Habit::Statements) || self.parens == 0 {
                    self.naming = Naming::Until(stops);
                }
            } else if listed(self.grammar.heads, word, loose) {
                self.naming = Naming::Next;
            } else if self.naming == Naming::Next {
                self.naming = Naming::None;
            }
        } else {
            match self.naming {
                Naming::None => {}
                Naming::Next => {
                    self.naming = Naming::None;
                    return Some(Token::Title);
                }
                Naming::Until(_) => return Some(Token::Title),
            }
        }
        if let Some((_, true)) = self.typed {
            return Some(Token::Title);
        }
        if self.has(Habit::Keys) && !member && word != "default" && self.key(to) {
            let class = self.has(Habit::Classes) && class_name(word);
            return Some(if class { Token::Title } else { Token::Number });
        }
        if known == Some(Token::Keyword) {
            return known;
        }
        let called = self.called(to);
        if called && !member && listed(self.grammar.called, word, loose) {
            return Some(Token::Keyword);
        }
        if called && (self.has(Habit::Calls) && !word.starts_with('$') || self.declares()) {
            return Some(Token::Title);
        }
        if called && self.has(Habit::Uses) {
            return Some(Token::Keyword);
        }
        if known.is_some() {
            return known;
        }
        if self.has(Habit::Suffix) && word.ends_with("_t") {
            return Some(Token::Title);
        }
        if member {
            return None;
        }
        if self.has(Habit::Classes) && class_name(word) {
            return Some(Token::Title);
        }
        (self.has(Habit::Constants) && constant_name(word)).then_some(Token::Number)
    }

    /// Whether the word that ends at `to` is a key: `name:`, or `name?:`.
    fn key(&self, to: usize) -> bool {
        self.scan.byte(to) == b':' || self.scan.has(to, "?:")
    }

    /// Whether a name here, with a `(` after it, is a new function's.
    pub fn declares(&self) -> bool {
        self.has(Habit::Declares)
            && self.types
            && self.angles == 0
            && (!self.has(Habit::Statements) || (self.parens == 0 && !self.giving))
    }

    fn sign(&mut self, byte: u8) {
        let at = self.scan.at;
        let next = self.scan.byte(at + 1);
        let statements = self.has(Habit::Statements);
        // `count++` is still a value
        self.value = matches!(byte, b')' | b']')
            || (self.value && matches!(byte, b'+' | b'-') && next == byte)
            || (self.value
                && matches!(byte, b'+' | b'-')
                && at > 0
                && self.scan.byte(at - 1) == byte);
        match self.naming {
            Naming::Until(stops) if !stops.contains(&byte) => {}
            _ => self.naming = Naming::None,
        }
        match byte {
            b'(' => self.parens += 1,
            b')' => {
                self.parens = self.parens.saturating_sub(1);
                if self.typed.is_some_and(|(open, _)| open > self.parens) {
                    self.typed = None;
                }
            }
            b'{' if !self.frames.is_empty() => self.frames.push(Frame::Brace),
            b'}' if self.frames.last() == Some(&Frame::Brace) => {
                self.frames.pop();
            }
            _ => {}
        }
        if statements && matches!(byte, b';' | b'{' | b'}') {
            self.parens = 0;
            self.giving = false;
        } else if byte == b'=' {
            self.giving = true;
        }
        if let Some((open, typed)) = &mut self.typed {
            match byte {
                b':' => *typed = true,
                b'=' | b',' | b'/' if *open == self.parens => *typed = false,
                _ => {}
            }
        }
        self.types &= match byte {
            b'<' => {
                self.angles += 1;
                true
            }
            b'>' if self.angles > 0 => {
                self.angles -= 1;
                true
            }
            b'*' | b'&' => statements,
            b':' => next == b':' || (at > 0 && self.scan.byte(at - 1) == b':'),
            b'[' | b']' | b'?' => true,
            b',' | b'.' => self.angles > 0,
            _ => false,
        };
        if !self.types {
            self.angles = 0;
        }
        if byte == b'.' && self.naming != Naming::None {
            // `Ficelle.Notes` is one name
            self.scan.paint(at, at + 1, Token::Title);
        }
        self.scan.skip();
    }
}

/// `Note`, `NoteList`, `HTTPServer`.
pub(super) fn class_name(word: &str) -> bool {
    word.len() > 1
        && word.starts_with(|first: char| first.is_ascii_uppercase())
        && word.contains(|letter: char| letter.is_ascii_lowercase())
}

/// `MAX_SIZE`
pub(super) fn constant_name(word: &str) -> bool {
    word.len() > 1
        && word.starts_with(|first: char| first.is_ascii_uppercase())
        && word
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}
