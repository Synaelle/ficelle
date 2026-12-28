// SPDX-License-Identifier: AGPL-3.0-or-later

//! What small things on a page stand for: a checkbox, a number, a language,
//! an address.

use super::html::Tag;
use super::words::{Say, Span};

/// The checkbox some apps write in signs, taken off the start of `line`.
pub(super) fn ticked(line: &mut [Span]) -> Option<bool> {
    let first = line.iter_mut().find(|span| !span.blank())?;
    let Say::Words(text) = &mut first.say else {
        return None;
    };
    let start = text.trim_start();
    let (ticked, len) = [
        ("[ ]", false),
        ("[x]", true),
        ("[X]", true),
        ("☐", false),
        ("☑", true),
        ("☒", true),
    ]
    .into_iter()
    .find_map(|(sign, ticked)| start.starts_with(sign).then_some((ticked, sign.len())))?;
    let rest = &start[len..];
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    *text = rest.trim_start().to_owned();
    Some(ticked)
}

/// What Word wrote before an item: its number, or its checkbox.
pub(super) fn numbered(marker: &str) -> (Option<u32>, Option<bool>) {
    let sign = marker.trim();
    match sign.chars().next() {
        Some('☐') => return (None, Some(false)),
        Some('☑' | '☒') => return (None, Some(true)),
        _ => {}
    }
    let closed = sign.ends_with(['.', ')']);
    // `1.2.` is the second item of its own list
    let word = sign
        .trim_matches(['.', '(', ')'])
        .rsplit('.')
        .next()
        .unwrap_or_default();
    if let Ok(number) = word.parse() {
        return (Some(number), None);
    }
    let letters = closed && !word.is_empty() && word.chars().all(char::is_alphabetic);
    // `b.` is 2, and `i.` more often the first than the ninth
    let number = match word.to_ascii_lowercase().as_bytes() {
        [b'i'] => 1,
        [letter @ b'a'..=b'z'] => u32::from(letter - b'a') + 1,
        _ => 1,
    };
    (letters.then_some(number), None)
}

/// The link between notes that `tag` is, copied from one.
pub(super) fn note(tag: &Tag) -> Option<String> {
    if !tag.has("data-wiki") {
        return None;
    }
    let part = |name: &str, sign: &str| {
        let part = tag.get(name).filter(|part| !part.is_empty());
        part.map_or_else(String::new, |part| format!("{sign}{part}"))
    };
    let target = part("data-target", "") + &part("data-heading", "#") + &part("data-alias", "|");
    (!target.is_empty() && !target.contains(['[', ']', '\n'])).then(|| format!("[[{target}]]"))
}

/// The language a page gives for its code.
pub(super) fn language(tag: &Tag) -> Option<String> {
    const STARTS: [&str; 3] = ["language-", "lang-", "highlight-source-"];
    let class = tag.get("class").unwrap_or_default();
    let mut words = class.split_whitespace();
    let named = words.find_map(|word| STARTS.iter().find_map(|start| word.strip_prefix(start)));
    let own = tag.get("data-lang").or_else(|| tag.get("data-language"));
    let name = named.map(str::to_owned).or(own.map(String::from))?;
    let end = |c: char| !c.is_alphanumeric() && !"+#-_.".contains(c);
    let name = name.split(end).next().unwrap_or_default();
    (!name.is_empty() && !matches!(name, "text" | "plaintext" | "none")).then(|| name.to_owned())
}

/// `url` when a note can lead there. A script or a file of this device is no
/// address.
pub(super) fn address(url: &str) -> Option<String> {
    let url: String = url.chars().filter(|c| !c.is_control()).collect();
    let url = url.trim();
    let scheme = url
        .split_once(':')
        .map(|(scheme, _)| scheme)
        .filter(|scheme| !scheme.contains(['/', '?', '#']));
    if let Some(scheme) = scheme {
        let known = ["http", "https", "ftp", "mailto", "tel"];
        if !known.iter().any(|known| scheme.eq_ignore_ascii_case(known)) {
            return None;
        }
    }
    if url.starts_with("//") {
        return Some(format!("https:{url}"));
    }
    (!url.is_empty()).then(|| url.to_owned())
}
