// SPDX-License-Identifier: AGPL-3.0-or-later

//! The reading place in a piece of code, and the colours found so far. It
//! only moves forward, so a block is read once however broken it is.

use std::cmp::Ordering;
use std::ops::Range;

use super::Token;

/// How far a guess looks ahead, in bytes. Without an end to it, a long line of
/// open brackets would be read again from each of them.
const AHEAD: usize = 400;

pub(super) struct Scan<'a> {
    pub code: &'a str,
    pub at: usize,
    pub found: Vec<(Range<usize>, Token)>,
}

impl<'a> Scan<'a> {
    pub fn new(code: &'a str) -> Self {
        Self {
            code,
            at: 0,
            found: Vec::new(),
        }
    }

    pub fn done(&self) -> bool {
        self.at >= self.code.len()
    }

    /// The byte at `at`, 0 past the end.
    pub fn byte(&self, at: usize) -> u8 {
        self.code.as_bytes().get(at).copied().unwrap_or(0)
    }

    /// Whether `text` is at `at`.
    pub fn has(&self, at: usize, text: &str) -> bool {
        self.code
            .as_bytes()
            .get(at..)
            .is_some_and(|rest| rest.starts_with(text.as_bytes()))
    }

    /// Gives what is between the two places a colour.
    pub fn paint(&mut self, from: usize, to: usize, token: Token) {
        if from >= to {
            return;
        }
        match self.found.last_mut() {
            Some((range, last)) if *last == token && range.end == from => range.end = to,
            _ => self.found.push((from..to, token)),
        }
    }

    /// Colours what comes next up to `to` and goes there.
    pub fn take(&mut self, to: usize, token: Token) {
        self.paint(self.at, to, token);
        self.at = to;
    }

    /// Goes over one character that means nothing.
    pub fn skip(&mut self) {
        self.at += self.code[self.at..]
            .chars()
            .next()
            .map_or(1, char::len_utf8);
    }

    /// Lets `read` colour what comes before `end` as if nothing followed.
    pub fn within(&mut self, end: usize, read: impl FnOnce(&mut Self)) {
        let whole = self.code;
        self.code = &whole[..end];
        read(self);
        self.code = whole;
        self.at = end;
    }

    /// Whether nothing but spaces stands before `at` on its line.
    pub fn opens_line(&self, at: usize) -> bool {
        self.code.as_bytes()[..at]
            .iter()
            .rev()
            .take(AHEAD)
            .find(|byte| !matches!(byte, b' ' | b'\t'))
            .is_none_or(|byte| *byte == b'\n')
    }

    /// The place of the first of `signs` from `from` on, or the end.
    pub fn find(&self, from: usize, signs: &[u8]) -> usize {
        self.over(from, |byte| !signs.contains(&byte))
    }

    /// The same for a guess, which looks only so far.
    pub fn near(&self, from: usize, signs: &[u8]) -> usize {
        let end = from + AHEAD;
        let bytes = self.code.as_bytes();
        let part = &bytes[from..bytes.len().min(end)];
        part.iter()
            .position(|byte| signs.contains(byte))
            .map_or(bytes.len(), |at| from + at)
    }

    /// The end of the line `from` is in, its line break left out.
    pub fn line_end(&self, from: usize) -> usize {
        self.find(from, b"\n")
    }

    /// Where `text` next ends, or the end.
    pub fn after(&self, from: usize, text: &str) -> usize {
        self.code
            .get(from..)
            .and_then(|rest| rest.find(text))
            .map_or(self.code.len(), |at| from + at + text.len())
    }

    /// The first place from `from` on whose byte is not `wanted`.
    pub fn over(&self, from: usize, wanted: impl Fn(u8) -> bool) -> usize {
        self.code
            .as_bytes()
            .get(from..)
            .and_then(|rest| rest.iter().position(|byte| !wanted(*byte)))
            .map_or(self.code.len(), |at| from + at)
    }

    /// Past the spaces and line breaks.
    pub fn past_space(&self, from: usize) -> usize {
        self.over(from, |byte| byte.is_ascii_whitespace())
    }

    /// Past the spaces, on the same line.
    pub fn past_blanks(&self, from: usize) -> usize {
        self.over(from, |byte| matches!(byte, b' ' | b'\t'))
    }

    /// Where the word at `from` ends, `from` itself when there is none.
    pub fn word_end(&self, from: usize) -> usize {
        self.word_with(from, b"")
    }

    /// The same for words that can also have the signs of `more` in them.
    pub fn word_with(&self, from: usize, more: &[u8]) -> usize {
        let mut at = from;
        loop {
            let byte = self.byte(at);
            if byte.is_ascii_alphanumeric() || byte == b'_' || (byte != 0 && more.contains(&byte)) {
                at += 1;
            } else if byte.is_ascii() {
                return at;
            } else {
                match self.code.get(at..).and_then(|rest| rest.chars().next()) {
                    Some(letter) if letter.is_alphanumeric() => at += letter.len_utf8(),
                    _ => return at,
                }
            }
        }
    }

    /// Whether a word starts at `at`, which a digit does not.
    pub fn letter(&self, at: usize) -> bool {
        !self.byte(at).is_ascii_digit() && self.wordy(at)
    }

    /// Whether what is at `at` is part of a word.
    pub fn wordy(&self, at: usize) -> bool {
        let byte = self.byte(at);
        byte.is_ascii_alphanumeric()
            || byte == b'_'
            || (!byte.is_ascii()
                && self
                    .code
                    .get(at..)
                    .and_then(|rest| rest.chars().next())
                    .is_some_and(char::is_alphanumeric))
    }

    /// Whether what is before `at` is part of a word.
    pub fn in_word(&self, at: usize) -> bool {
        self.code[..at]
            .chars()
            .next_back()
            .is_some_and(|last| last == '_' || last.is_alphanumeric())
    }

    /// Where the number at `from` ends, its unit or suffix included. `gap`
    /// can stand between two digits.
    pub fn number_end(&self, from: usize, gap: u8) -> usize {
        let bytes = self.code.as_bytes();
        let hex = matches!(bytes.get(from + 1), Some(b'x' | b'X'));
        let mut at = from;
        let mut dot = false;
        while let Some(byte) = bytes.get(at) {
            let next = self.byte(at + 1);
            let power = if hex {
                matches!(byte, b'p' | b'P')
            } else {
                matches!(byte, b'e' | b'E')
            };
            if power && matches!(next, b'+' | b'-') && self.byte(at + 2).is_ascii_digit() {
                at += 2;
            } else if byte.is_ascii_alphanumeric()
                || *byte == b'_'
                || (*byte == gap && next.is_ascii_alphanumeric())
            {
                at += 1;
            } else if *byte == b'.' && !dot && next != b'.' && !next.is_ascii_alphabetic() {
                dot = true;
                at += 1;
            } else {
                break;
            }
        }
        at
    }

    /// Where the text in quotes that opened before `from` ends, `close`
    /// included. One that is not closed ends with its line, or with the code
    /// when it can have `lines`.
    pub fn quote_end(&self, from: usize, close: u8, escape: u8, lines: bool) -> usize {
        let bytes = self.code.as_bytes();
        let mut at = from;
        while let Some(byte) = bytes.get(at) {
            if *byte == close {
                return at + 1;
            } else if *byte == b'\n' && !lines {
                return at;
            }
            at += 1;
            if *byte == escape && (lines || self.byte(at) != b'\n') && at < bytes.len() {
                at += self.code[at..].chars().next().map_or(1, char::len_utf8);
            }
        }
        bytes.len()
    }

    /// Past the bracket that closes the one at `from`, if it is close by.
    pub fn bracket_end(&self, from: usize) -> Option<usize> {
        // elsewhere a `<` only compares
        let angles = self.byte(from) == b'<';
        let mut open = 0_usize;
        let mut at = from;
        while at < self.code.len().min(from + AHEAD) {
            match self.byte(at) {
                b'"' => {
                    at = self.quote_end(at + 1, b'"', b'\\', false);
                    continue;
                }
                b'<' | b'>' if !angles => {}
                b'(' | b'[' | b'{' | b'<' => open += 1,
                // an arrow closes nothing
                b'>' if matches!(self.byte(at - 1), b'=' | b'-') => {}
                b')' | b']' | b'}' | b'>' => {
                    open = open.saturating_sub(1);
                    if open == 0 {
                        return Some(at + 1);
                    }
                }
                _ => {}
            }
            at += 1;
        }
        None
    }

    /// The same, or the end of the line when nothing closes it.
    pub fn bracket_or_line(&self, from: usize) -> usize {
        self.bracket_end(from)
            .unwrap_or_else(|| self.line_end(from))
    }
}

/// Whether `word` is in `words`, a list in order with a space between words.
/// With `loose`, capitals do not count and the list has none.
pub(super) fn listed(words: &str, word: &str, loose: bool) -> bool {
    let (words, word) = (words.as_bytes(), word.as_bytes());
    let (mut low, mut high) = (0, words.len());
    while low < high {
        let mut from = usize::midpoint(low, high);
        while from > low && words[from - 1] != b' ' {
            from -= 1;
        }
        // both are read together until they differ
        let mut at = 0;
        let order = loop {
            let theirs = words.get(from + at).copied().filter(|byte| *byte != b' ');
            let ours = word.get(at).map(|byte| {
                if loose {
                    byte.to_ascii_lowercase()
                } else {
                    *byte
                }
            });
            if theirs != ours || ours.is_none() {
                break theirs.cmp(&ours);
            }
            at += 1;
        };
        match order {
            Ordering::Equal => return true,
            Ordering::Less => {
                low = from + at;
                while low < high && words[low] != b' ' {
                    low += 1;
                }
                low += 1;
            }
            Ordering::Greater => high = from.saturating_sub(1),
        }
    }
    false
}
