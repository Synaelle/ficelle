// SPDX-License-Identifier: AGPL-3.0-or-later

//! Takes out of a report what could say something about the person's notes or
//! computer: the name in a home folder, mail addresses and the notes' titles.

/// A title shorter than this cannot be told from ordinary words.
const SHORTEST: usize = 3;

/// `text` with everything between the first and the last backtick or double
/// quote left out: a program's error quotes the words it failed on.
pub fn quoted_out(text: &str) -> String {
    let mut out = text.to_owned();
    for quote in ['`', '"'] {
        if let (Some(from), Some(to)) = (out.find(quote), out.rfind(quote))
            && from < to
        {
            out.replace_range(from + 1..to, "…");
        }
    }
    out
}

/// How long the start of `text` is that ends before a separator, a quote or
/// the end of the line. A name may hold spaces: more is taken out rather than
/// less.
fn name(text: &str) -> usize {
    text.find(['/', '\\', '\'', '"', '\n'])
        .unwrap_or(text.len())
}

/// The length of a home folder's path that `text` starts with.
fn home(text: &str) -> Option<usize> {
    let after = |text: &str| {
        let rest = text.trim_start_matches(['/', '\\']);
        (rest.len() < text.len()).then(|| text.len() - rest.len())
    };
    let bytes = text.as_bytes();
    let drive = bytes.first().is_some_and(u8::is_ascii_alphabetic) && bytes.get(1) == Some(&b':');
    let from = if drive {
        let slash = 2 + after(&text[2..])?;
        let users = text.get(slash..slash + 5)?;
        if !users.eq_ignore_ascii_case("users") {
            return None;
        }
        slash + 5 + after(&text[slash + 5..])?
    } else {
        let found = ["/home/", "/Users/"]
            .iter()
            .find(|own| text.starts_with(**own));
        found?.len()
    };
    let long = name(&text[from..]);
    (long > 0).then_some(from + long)
}

/// Letters a mail address is made of.
fn in_mail(letter: char) -> bool {
    letter.is_alphanumeric() || matches!(letter, '.' | '_' | '-' | '+')
}

fn without_mails(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('@') {
        let before = rest[..at].trim_end_matches(in_mail).len();
        let after = &rest[at + 1..];
        let long = after.find(|letter| !in_mail(letter)).unwrap_or(after.len());
        if before < at && after[..long].contains('.') {
            out.push_str(&rest[..before]);
            out.push_str("[email]");
        } else {
            out.push_str(&rest[..=at + long]);
        }
        rest = &after[long..];
    }
    out + rest
}

fn without_homes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(letter) = text[at..].chars().next() {
        if let Some(long) = home(&text[at..]) {
            out.push('~');
            at += long;
        } else {
            out.push(letter);
            at += letter.len_utf8();
        }
    }
    out
}

/// `text` with every place `title` is said, in any case, called `[title]`.
fn without_title(text: &str, title: &str) -> String {
    let low = |letter: char| letter.to_lowercase();
    let wanted: Vec<char> = title.chars().flat_map(low).collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    'text: while at < text.len() {
        let mut wants = wanted.iter();
        for (from, letter) in text[at..].char_indices() {
            if wants.as_slice().is_empty() {
                out.push_str("[title]");
                at += from;
                continue 'text;
            }
            if !low(letter).all(|letter| wants.next() == Some(&letter)) {
                break;
            }
            if wants.as_slice().is_empty() {
                out.push_str("[title]");
                at += from + letter.len_utf8();
                continue 'text;
            }
        }
        let Some(letter) = text[at..].chars().next() else {
            break;
        };
        out.push(letter);
        at += letter.len_utf8();
    }
    out
}

/// `text` without home folders, mail addresses and `titles`.
pub fn scrub(text: &str, titles: &[&str]) -> String {
    let mut out = without_mails(&without_homes(text));
    let mut known: Vec<&str> = titles
        .iter()
        .map(|title| title.trim())
        .filter(|title| title.chars().count() >= SHORTEST)
        .collect();
    // the longest first: a title inside another goes with it
    known.sort_by_key(|title| std::cmp::Reverse(title.len()));
    known.dedup();
    for title in known {
        out = without_title(&out, title);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_folders_mails_and_titles_go() {
        let text = [
            "open C:\\Users\\Camille Durand\\AppData\\Roaming\\vault.db failed",
            "read /home/camille/notes/x and /Users/camille/Library/y",
            "mail kim@example.org refused",
            "note \"Medical results (2026)\" failed to save, and medical RESULTS (2026) again",
            "title Tax return 2025 [draft] gone",
        ]
        .join("\n");
        let titles = [
            "Medical results (2026)",
            "Tax return 2025 [draft]",
            "ab",
            "Tax",
        ];
        let out = scrub(&text, &titles);
        for secret in [
            "Camille",
            "camille",
            "kim@",
            "Medical",
            "medical",
            "Tax return",
        ] {
            assert!(!out.contains(secret), "{secret} in {out}");
        }
        assert!(out.contains("~\\AppData\\Roaming\\vault.db"));
        assert!(out.contains("~/notes/x and ~/Library/y"));
        assert!(out.contains("mail [email] refused"));
        assert_eq!(out.matches("[title]").count(), 3);
        // two letters are too few to be told from ordinary words
        assert_eq!(scrub("about tabs", &["ab"]), "about tabs");
        assert_eq!(scrub("ÉTÉ à Paris", &["été à"]), "[title] Paris");
        assert_eq!(scrub("a @ b, @x and c@d", &[]), "a @ b, @x and c@d");
    }

    #[test]
    fn what_an_error_quotes_is_left_out() {
        let said = "byte index 5 is not a char boundary; it is inside 'é' of `my secret\ntext`";
        assert!(!quoted_out(said).contains("secret"));
        assert_eq!(quoted_out("no quotes"), "no quotes");
        assert_eq!(
            quoted_out("called on Err: \"a\" and \"b\"!"),
            "called on Err: \"…\"!"
        );
    }
}
