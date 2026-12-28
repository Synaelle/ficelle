// SPDX-License-Identifier: AGPL-3.0-or-later

//! The words of a text worth checking. Addresses, paths, file names, names
//! in capitals and everything with a digit are no mistakes, and a page full
//! of red lines hides the real ones: when in doubt a word is left alone.

use std::borrow::Cow;
use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

/// French words that lose their last letter before a vowel. What follows the
/// apostrophe is a word of its own.
const ELIDED: &[&str] = &[
    "c", "d", "j", "l", "m", "n", "s", "t", "qu", "entr", "jusqu", "lorsqu", "presqu", "puisqu",
    "quelqu", "quoiqu",
];

/// Up to here a word in capitals is taken for an abbreviation.
const CAPITALS_MAX: usize = 5;

/// Longer than any word: a key, or a line that lost its spaces.
const LETTERS_MAX: usize = 50;

/// A word to check, as places in the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Word {
    /// The word itself, which gets the red line.
    pub(crate) range: Range<usize>,
    /// The words it is written together with, less the French article:
    /// "week-end" for "week", "aujourd'hui" for itself. Where this is right,
    /// so is the word.
    pub(crate) joined: Range<usize>,
    /// The same with everything before the apostrophe: "quelqu'un" for "un".
    pub(crate) full: Range<usize>,
}

/// The words of `text` to check, in order.
pub(crate) fn words(text: &str) -> Vec<Word> {
    let mut found = Vec::new();
    let mut parts: Vec<Range<usize>> = Vec::new();
    for chunk in chunks(text) {
        if is_address(&text[chunk.clone()]) {
            continue;
        }
        for (at, word) in text[chunk.clone()].unicode_word_indices() {
            let start = chunk.start + at;
            if let Some(last) = parts.last()
                && !is_hyphen(&text[last.end..start])
            {
                compound(text, &parts, &mut found);
                parts.clear();
            }
            parts.push(start..start + word.len());
        }
        compound(text, &parts, &mut found);
        parts.clear();
    }
    found
}

/// The word as dictionaries write it: a straight apostrophe, a plain hyphen
/// and no invisible signs.
pub(crate) fn plain(word: &str) -> Cow<'_, str> {
    if word.is_ascii() {
        return Cow::Borrowed(word);
    }
    let signs = |c| is_apostrophe(c) || is_hyphen_sign(c) || is_invisible(c);
    if !word.contains(signs) {
        return Cow::Borrowed(word);
    }
    let own = word.chars().filter(|c| !is_invisible(*c)).map(|c| match c {
        c if is_apostrophe(c) => '\'',
        c if is_hyphen_sign(c) => '-',
        c => c,
    });
    Cow::Owned(own.collect())
}

/// The text cut at spaces, and between the words and the address of a link
/// written in Markdown.
fn chunks(text: &str) -> impl Iterator<Item = Range<usize>> {
    let mut start = 0;
    text.split_inclusive(char::is_whitespace)
        .flat_map(|piece| piece.split_inclusive("]("))
        .map(move |piece| {
            let own = start..start + piece.trim_end().len();
            start += piece.len();
            own
        })
}

/// A web or mail address, a path, a file with its folder, a tag or a name
/// after an @.
fn is_address(chunk: &str) -> bool {
    let own = chunk
        .trim_start_matches(|c: char| !c.is_alphanumeric() && !"/\\~.@#".contains(c))
        .trim_end_matches(|c: char| !c.is_alphanumeric() && c != '/');
    if !own.contains(['/', '\\', '@', '#', '.']) {
        return false;
    }
    let before_letter = |sign: char| {
        own.match_indices(sign)
            .any(|(at, _)| own[at + 1..].starts_with(char::is_alphanumeric))
    };
    let slashes = own.matches('/').count();
    own.contains("://")
        || own.starts_with(['/', '#'])
        || ["~/", "./", "../"].iter().any(|start| own.starts_with(start))
        || own.get(..4).is_some_and(|start| start.eq_ignore_ascii_case("www."))
        || before_letter('@')
        || before_letter('\\')
        // "et/ou" is two words, "src/main.rs" and "apps/desktop/src" are none
        || slashes > 1
        || slashes == 1 && own.contains(|c: char| c == '.' || c == '_' || c.is_numeric())
}

/// Words with one hyphen between each, or a word alone.
fn compound(text: &str, parts: &[Range<usize>], found: &mut Vec<Word>) {
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
        return;
    };
    let full = first.start..last.end;
    let whole = &text[full.clone()];
    // "étudiant·e" has no entry in any dictionary, and a letter with its
    // accent as a sign of its own is not found in one
    if whole.contains(|c: char| c.is_numeric() || c == '_' || c == '·' || is_accent(c)) {
        return;
    }
    let cut = whole.contains([':', '.']);
    if cut && !lacks_space(whole) {
        return;
    }
    let joined = after_elision(text, first).start..full.end;
    for part in parts {
        let mut start = part.start;
        for piece in text[part.clone()].split([':', '.']) {
            let own = start..start + piece.len();
            start = own.end + 1;
            let after = after_elision(text, &own);
            let range = before_genitive(text, &after);
            if left_alone(&text[range.clone()]) {
                continue;
            }
            found.push(if cut {
                Word {
                    range,
                    joined: after,
                    full: own,
                }
            } else {
                Word {
                    range,
                    joined: joined.clone(),
                    full: full.clone(),
                }
            });
        }
    }
}

/// Whether a point or a colon in the middle of a word is one with its space
/// forgotten, "fin.Début". Otherwise it is a file, a site or "e.g".
fn lacks_space(whole: &str) -> bool {
    let long = |piece: &str| piece.chars().nth(1).is_some();
    whole.split([':', '.']).all(long)
        && whole
            .split('.')
            .skip(1)
            .all(|piece| piece.starts_with(char::is_uppercase))
}

/// "l'été" from its "été" on.
fn after_elision(text: &str, word: &Range<usize>) -> Range<usize> {
    let mut start = word.start;
    while let Some((at, sign)) = text[start..word.end]
        .char_indices()
        .find(|(_, c)| is_apostrophe(*c))
    {
        let before = &text[start..start + at];
        if !ELIDED.iter().any(|own| own.eq_ignore_ascii_case(before)) {
            break;
        }
        start += at + sign.len_utf8();
    }
    start..word.end
}

/// "Marie's" up to its "Marie".
fn before_genitive(text: &str, word: &Range<usize>) -> Range<usize> {
    let own = &text[word.clone()];
    let end = own
        .strip_suffix(['s', 'S'])
        .and_then(|own| own.strip_suffix(is_apostrophe))
        .map_or(word.end, |own| word.start + own.len());
    word.start..end
}

/// A letter alone, an abbreviation (NASA, PDFs), a name such as `GitHub`, or
/// too long to be a word.
fn left_alone(word: &str) -> bool {
    let letters = word.chars().filter(|c| !is_invisible(*c)).count();
    if !(2..=LETTERS_MAX).contains(&letters) {
        return true;
    }
    let capital_inside = word.chars().skip(1).any(char::is_uppercase);
    capital_inside && (letters <= CAPITALS_MAX || word.chars().any(char::is_lowercase))
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}' | '\u{2018}' | '\u{2bc}' | '\u{ff07}')
}

fn is_hyphen(between: &str) -> bool {
    let mut signs = between.chars();
    signs.next().is_some_and(is_hyphen_sign) && signs.next().is_none()
}

fn is_hyphen_sign(c: char) -> bool {
    matches!(c, '-' | '\u{2010}' | '\u{2011}')
}

/// A place where a word may be cut at the end of a line, and joiners.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}'
    )
}

fn is_accent(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words to check, each on its own.
    fn found(text: &str) -> Vec<&str> {
        words(text)
            .into_iter()
            .map(|word| &text[word.range])
            .collect()
    }

    /// The first word with what it is written together with.
    fn around(text: &str) -> [&str; 3] {
        let word = words(text).swap_remove(0);
        [&text[word.range], &text[word.joined], &text[word.full]]
    }

    #[test]
    fn a_sentence_is_its_words() {
        assert_eq!(
            found("Order more cedar posts, then call (again)!"),
            ["Order", "more", "cedar", "posts", "then", "call", "again"]
        );
        assert_eq!(
            found("Où est-ce\u{a0}? «\u{a0}Là-bas\u{a0}», dit-elle…"),
            ["Où", "est", "ce", "Là", "bas", "dit", "elle"]
        );
        assert_eq!(
            found("un,deux;trois—quatre"),
            ["un", "deux", "trois", "quatre"]
        );
        assert_eq!(found("**gras** et ~~barré~~"), ["gras", "et", "barré"]);
    }

    #[test]
    fn nothing_gives_nothing() {
        assert_eq!(found(""), [""; 0]);
        assert_eq!(found(" \n\t … - ' 😀 \u{fffc}"), [""; 0]);
    }

    #[test]
    fn places_are_in_the_text_whatever_comes_before() {
        let text = "😀 é\n\n  l’été  fini";
        let places: Vec<_> = words(text).into_iter().map(|word| word.range).collect();
        assert_eq!(&text[places[0].clone()], "été");
        assert_eq!(places[1], text.len() - 4..text.len());
    }

    #[test]
    fn elisions_leave_the_word_after_them() {
        for sign in ["'", "’"] {
            let text = "l'été d'abord qu'il jusqu'ici L'Été s'entr'aider".replace('\'', sign);
            assert_eq!(found(&text), ["été", "abord", "il", "ici", "Été", "aider"]);
        }
    }

    #[test]
    fn words_with_an_apostrophe_of_their_own_stay_whole() {
        assert_eq!(
            found("aujourd'hui prud’homme don't we’ll o'clock"),
            ["aujourd'hui", "prud’homme", "don't", "we’ll", "o'clock"]
        );
        assert_eq!(found("d'aujourd'hui"), ["aujourd'hui"]);
        assert_eq!(around("quelqu'un"), ["un", "un", "quelqu'un"]);
        assert_eq!(around("c'mon"), ["mon", "mon", "c'mon"]);
    }

    #[test]
    fn a_genitive_is_checked_without_its_s() {
        assert_eq!(around("Marie's"), ["Marie", "Marie's", "Marie's"]);
        assert_eq!(found("the dogs’ bowl, it's"), ["the", "dogs", "bowl", "it"]);
    }

    #[test]
    fn quotes_are_not_apostrophes() {
        assert_eq!(found("'hello' ‘world’"), ["hello", "world"]);
    }

    #[test]
    fn hyphens_give_the_parts_and_the_whole() {
        assert_eq!(found("arc-en-ciel"), ["arc", "en", "ciel"]);
        assert_eq!(around("week-end"), ["week", "week-end", "week-end"]);
        assert_eq!(
            around("l'après-midi"),
            ["après", "après-midi", "l'après-midi"]
        );
        assert_eq!(found("donne-m'en"), ["donne", "en"]);
        // not one word: a dash typed as two hyphens
        assert_eq!(around("fin--début"), ["fin", "fin", "fin"]);
        assert_eq!(found("pré- et post-"), ["pré", "et", "post"]);
        assert_eq!(
            around("peut\u{2011}être"),
            ["peut", "peut\u{2011}être", "peut\u{2011}être"]
        );
    }

    #[test]
    fn anything_with_a_digit_is_left_alone() {
        assert_eq!(
            found("1er 2e 10h30 mp3 3D covid-19 sha-256 v2 10,5 10 000 H2O"),
            [""; 0]
        );
    }

    #[test]
    fn addresses_are_left_alone() {
        for text in [
            "https://exemple.fr/une-page?mot=oui#bas",
            "(http://exemple.fr)",
            "www.exemple.fr",
            "WWW.exemple.fr",
            "exemple.fr",
            "marie.dupont@exemple.fr",
            "<marie@exemple.fr>,",
            "mailto:marie@exemple.fr",
            "@marie",
            "#projet",
        ] {
            assert_eq!(found(text), [""; 0], "{text}");
        }
        assert_eq!(
            found("voir https://exemple.fr/page demain"),
            ["voir", "demain"]
        );
    }

    #[test]
    fn the_words_of_a_markdown_link_are_checked_and_not_its_address() {
        assert_eq!(
            found("[ma page](https://exemple.fr/page) et [note](notes/plan.md)"),
            ["ma", "page", "et", "note"]
        );
    }

    #[test]
    fn paths_and_files_are_left_alone() {
        for text in [
            r"C:\Users\marie\Notes",
            "C:/Users/marie",
            r"\\serveur\dossier",
            "/usr/share/hunspell",
            "~/notes",
            "./build",
            "../images",
            "src/main.rs",
            "apps/desktop/src",
            "main.rs",
            "notes.tar.gz",
            "snake_case",
            "_privé_x",
        ] {
            assert_eq!(found(text), [""; 0], "{text}");
        }
        assert_eq!(found("et/ou. and/or"), ["et", "ou", "and", "or"]);
    }

    #[test]
    fn a_forgotten_space_still_makes_two_words() {
        assert_eq!(found("fin.Début"), ["fin", "Début"]);
        assert_eq!(found("Attention:ceci"), ["Attention", "ceci"]);
        assert_eq!(around("fin.Début"), ["fin", "fin", "fin"]);
        assert_eq!(found("e.g. p.ex. U.S.A."), [""; 0]);
    }

    #[test]
    fn names_with_capitals_inside_and_abbreviations_are_left_alone() {
        assert_eq!(
            found("GitHub iPhone JavaScript PhD NASA PDFs SNCF OK XIXe McDonald"),
            [""; 0]
        );
        assert_eq!(found("BONJOUR Paris"), ["BONJOUR", "Paris"]);
    }

    #[test]
    fn letters_alone_and_endless_words_are_left_alone() {
        assert_eq!(found("a à y x l'"), [""; 0]);
        assert_eq!(found(&"abcdef".repeat(20)), [""; 0]);
    }

    #[test]
    fn inclusive_writing_and_split_accents_are_left_alone() {
        assert_eq!(found("étudiant·e·s e\u{301}te\u{301}"), [""; 0]);
    }

    #[test]
    fn dictionaries_get_plain_signs() {
        assert_eq!(plain("aujourd’hui"), "aujourd'hui");
        assert_eq!(plain("peut\u{2011}être"), "peut-être");
        assert_eq!(plain("extra\u{ad}ordinaire"), "extraordinaire");
        assert!(matches!(plain("été"), Cow::Borrowed("été")));
    }

    #[test]
    fn any_mix_of_signs_gives_places_inside_the_text() {
        const SIGNS: &[&str] = &[
            "l", "é", "qu", "'", "’", "-", ".", ":", "/", "\\", "@", "#", " ", "\n", "](", "s",
            "A", "\u{ad}", "\u{301}", "語", "😀", "7", "_", "·", "ß", "\u{a0}",
        ];
        // a small generator, the same texts at each run
        let mut seed = 7_u64;
        for _ in 0..20_000 {
            let mut text = String::new();
            for _ in 0..12 {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                text.push_str(SIGNS[usize::try_from(seed >> 33).unwrap() % SIGNS.len()]);
            }
            let mut end = 0;
            for word in words(&text) {
                assert!(word.range.start >= end, "{text:?}");
                assert!(!text[word.range.clone()].is_empty());
                assert!(text.get(word.joined).is_some() && text.get(word.full).is_some());
                end = word.range.end;
            }
        }
    }
}
