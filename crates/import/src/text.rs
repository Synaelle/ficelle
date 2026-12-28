// SPDX-License-Identifier: AGPL-3.0-or-later

//! Text searched and cut the way the web version of the importers did it.
//! The keys of many notes hold a hash of their text, so text read a little
//! differently would bring in again every note imported before.

use regex::{Captures, Regex};

/// What a pattern means by `\s`, inside brackets.
const SPACES: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

/// Builds a pattern once, on its first use.
macro_rules! re {
    ($pattern:expr) => {{
        static RE: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| $crate::text::pattern($pattern));
        &*RE
    }};
}
pub(crate) use re;

/// A pattern read as JavaScript reads it: `\d` and `\w` are ASCII, `\s` has
/// the byte order mark, and `.` stops at every kind of line break. `[^]` is
/// any letter at all.
pub(crate) fn pattern(source: &str) -> Regex {
    let mut out = String::with_capacity(source.len() * 2);
    let mut letters = source.chars().peekable();
    let mut inside = false;
    while let Some(letter) = letters.next() {
        let class = match letter {
            '\\' => match letters.next() {
                Some('s') => SPACES,
                Some('d') => "0-9",
                Some('w') => "0-9A-Za-z_",
                other => {
                    out.push('\\');
                    out.extend(other);
                    continue;
                }
            },
            '.' if !inside => {
                out.push_str(r"[^\n\r\x{2028}\x{2029}]");
                continue;
            }
            '[' if !inside => {
                if letters.clone().take(2).eq("^]".chars()) {
                    letters.nth(1);
                    out.push_str("(?s:.)");
                    continue;
                }
                inside = true;
                out.push(letter);
                continue;
            }
            ']' => {
                inside = false;
                out.push(letter);
                continue;
            }
            _ => {
                out.push(letter);
                continue;
            }
        };
        if inside {
            out.push_str(class);
        } else {
            out.push('[');
            out.push_str(class);
            out.push(']');
        }
    }
    Regex::new(&out).expect("the patterns of the importers are valid")
}

/// Whether JavaScript takes a letter for a space.
pub(crate) fn is_space(letter: char) -> bool {
    matches!(
        letter,
        '\t'..='\r'
            | ' '
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

pub(crate) fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}

pub(crate) fn trim_end(text: &str) -> &str {
    text.trim_end_matches(is_space)
}

/// Words with one space between them.
pub(crate) fn one_line(text: &str) -> String {
    let words: Vec<&str> = text.split(is_space).filter(|w| !w.is_empty()).collect();
    words.join(" ")
}

/// Windows and old Mac line breaks as `\n`.
pub(crate) fn unix_lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// The length a browser counts, in pieces of 16 bits.
pub(crate) fn wide_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The start of a text, `most` long as [`wide_len`] counts. A sign that the
/// cut would halve is left out.
pub(crate) fn start(text: &str, most: usize) -> &str {
    let mut count = 0;
    let end = text.char_indices().find(|(_, letter)| {
        count += letter.len_utf16();
        count > most
    });
    end.map_or(text, |(at, _)| &text[..at])
}

/// Replaces what `find` matches where `change` agrees, given what comes
/// after the match. For patterns that look ahead, which [`Regex`] does not.
/// Refused, the next match is looked for one letter further.
pub(crate) fn replace_where(
    text: &str,
    find: &Regex,
    mut change: impl FnMut(&Captures, &str) -> Option<String>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut kept = 0;
    let mut at = 0;
    while at <= text.len()
        && let Some(found) = find.captures_at(text, at)
    {
        let all = found.get_match();
        if let Some(new) = change(&found, &text[all.end()..]) {
            out.push_str(&text[kept..all.start()]);
            out.push_str(&new);
            kept = all.end();
            at = all.end().max(all.start() + 1);
        } else {
            at = all.start() + 1;
        }
        while !text.is_char_boundary(at) {
            at += 1;
        }
    }
    out.push_str(&text[kept..]);
    out
}

/// A group of a match, empty when it took no part.
pub(crate) fn group<'t>(found: &Captures<'t>, index: usize) -> &'t str {
    found.get(index).map_or("", |group| group.as_str())
}

/// An address with its `%20` read, `None` when it is not a written one.
pub(crate) fn percent_decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        rest = after;
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let digit = |at: usize| char::from(*rest.get(at)?).to_digit(16);
        bytes.push(u8::try_from(digit(0)? * 16 + digit(1)?).ok()?);
        rest = &rest[2..];
    }
    String::from_utf8(bytes).ok()
}

/// The same, or the text as it is.
pub(crate) fn decoded(text: &str) -> String {
    percent_decoded(text).unwrap_or_else(|| text.to_owned())
}

/// `name`, else `name 2`, `name 3`… before the ending, the first not taken.
pub(crate) fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let (stem, ending) = name.split_at(name.rfind('.').unwrap_or(name.len()));
    let mut free = name.to_owned();
    let mut n = 2;
    while taken(&free) {
        free = format!("{stem} {n}{ending}");
        n += 1;
    }
    free
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_mean_what_they_meant_in_the_browser() {
        assert!(pattern(r"^\s$").is_match("\u{feff}"));
        assert!(!pattern(r"^\s$").is_match("\u{85}"));
        assert!(!pattern(r"^[\w]$").is_match("é"));
        assert!(!pattern(r"^\d$").is_match("٣"));
        assert!(!pattern("^.$").is_match("\r"));
        assert!(pattern(r"^[^][.]\.$").is_match("\n.."));
    }

    #[test]
    fn a_refused_match_is_looked_for_further_on() {
        let find = pattern("(é?)a");
        let out = replace_where("éa aab", &find, |_, after| {
            (!after.starts_with(' ')).then(|| "x".to_owned())
        });
        assert_eq!(out, "éa xxb");
    }

    #[test]
    fn a_cut_never_halves_a_sign() {
        assert_eq!(start("ab🌱c", 3), "ab");
        assert_eq!(start("ab🌱c", 4), "ab🌱");
        assert_eq!(start("ab", 4), "ab");
    }

    #[test]
    fn names_are_made_free_before_their_ending() {
        let taken = ["a.png", "a 2.png", "b"];
        let free = |name: &str| free_name(name, |n| taken.contains(&n));
        assert_eq!(free("a.png"), "a 3.png");
        assert_eq!(free("b"), "b 2");
        assert_eq!(free("c"), "c");
    }

    #[test]
    fn addresses_that_are_not_written_ones_stay() {
        assert_eq!(decoded("caf%C3%A9 1"), "café 1");
        assert_eq!(decoded("100% sure"), "100% sure");
        assert_eq!(decoded("%E9"), "%E9");
    }
}
