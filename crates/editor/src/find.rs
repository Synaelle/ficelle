// SPDX-License-Identifier: AGPL-3.0-or-later

//! Finding words in a row of a note, whatever their case and accents.

use std::ops::Range;
use std::sync::OnceLock;

/// Each letter and the same one with accents, lowercase. A capital is made
/// lowercase before it is looked up. `ς` is the `σ` that ends a word.
const LETTERS: &str = "\
aàáâãäåāăąǎǟǡǻȁȃȧḁạảấầẩẫậắằẳẵặ bḃḅḇ cçćĉċčḉ dďḋḍḏḑḓ eèéêëēĕėęěȅȇȩḕḗḙḛḝẹẻẽếềểễệ fḟ gĝğġģǧǵḡ \
hĥȟḣḥḧḩḫẖ iìíîïĩīĭįǐȉȋḭḯỉị jĵǰ kķǩḱḳḵ lĺļľḷḹḻḽ mḿṁṃ nñńņňǹṅṇṉṋ \
oòóôõöōŏőơǒǫǭȍȏȫȭȯȱṍṏṑṓọỏốồổỗộớờởỡợ pṕṗ rŕŗřȑȓṙṛṝṟ sśŝşšșṡṣṥṧṩ tţťțṫṭṯṱẗ \
uùúûüũūŭůűųưǔǖǘǚǜȕȗṳṵṷṹṻụủứừửữự vṽṿ wŵẁẃẅẇẉẘ xẋẍ yýÿŷȳẏẙỳỵỷỹ zźżžẑẓẕ æǣǽ øǿ ʒǯ \
αάἀἁἂἃἄἅἆἇὰ\u{1f71}ᾀᾁᾂᾃᾄᾅᾆᾇᾰᾱᾲᾳᾴᾶᾷ εέἐἑἒἓἔἕὲ\u{1f73} ηήἠἡἢἣἤἥἦἧὴ\u{1f75}ᾐᾑᾒᾓᾔᾕᾖᾗῂῃῄῆῇ \
ιΐίϊἰἱἲἳἴἵἶἷὶ\u{1f77}\u{1fbe}ῐῑῒ\u{1fd3}ῖῗ οόὀὁὂὃὄὅὸ\u{1f79} ρῤῥ σς \
υΰϋύὐὑὒὓὔὕὖὗὺ\u{1f7b}ῠῡῢ\u{1fe3}ῦῧ ωώὠὡὢὣὤὥὦὧὼ\u{1f7d}ᾠᾡᾢᾣᾤᾥᾦᾧῲῳῴῶῷ аӑӓ гѓ еѐёӗ жӂӝ зӟ ийѝӣӥ кќ \
оӧ уўӯӱӳ чӵ ыӹ эӭ ії ѵѷ әӛ өӫ";

/// The accents that are characters of their own, written after their letter,
/// and the signs that say how to draw the one before them.
const ACCENTS: [(char, char); 15] = [
    ('\u{300}', '\u{36f}'),
    ('\u{483}', '\u{489}'),
    // Hebrew and Arabic vowels
    ('\u{591}', '\u{5bd}'),
    ('\u{5bf}', '\u{5bf}'),
    ('\u{5c1}', '\u{5c2}'),
    ('\u{5c4}', '\u{5c5}'),
    ('\u{5c7}', '\u{5c7}'),
    ('\u{610}', '\u{61a}'),
    ('\u{64b}', '\u{65f}'),
    ('\u{670}', '\u{670}'),
    ('\u{1ab0}', '\u{1aff}'),
    ('\u{1dc0}', '\u{1dff}'),
    ('\u{20d0}', '\u{20f0}'),
    ('\u{fe00}', '\u{fe0f}'),
    ('\u{fe20}', '\u{fe2f}'),
];

/// The letters with accents and what they are without, in order.
fn letters() -> &'static [(char, char)] {
    static TABLE: OnceLock<Vec<(char, char)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = Vec::new();
        for group in LETTERS.split_whitespace() {
            let mut group = group.chars();
            if let Some(plain) = group.next() {
                table.extend(group.map(|accented| (accented, plain)));
            }
        }
        table.sort_unstable();
        table
    })
}

/// `c` in lowercase and without its accent. `None` for an accent alone.
fn folded(c: char) -> Option<char> {
    if c.is_ascii() {
        return Some(c.to_ascii_lowercase());
    }
    if ACCENTS.iter().any(|(from, to)| (*from..=*to).contains(&c)) {
        return None;
    }
    // `İ` is the only one made of two, an `i` and its dot
    let c = c.to_lowercase().next().unwrap_or(c);
    let table = letters();
    let found = table.binary_search_by_key(&c, |(accented, _)| *accented);
    Some(found.map_or(c, |at| table[at].1))
}

/// Words to look for, ready to be looked for in many rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Finder {
    /// Empty when nothing can match.
    wanted: Vec<char>,
}

impl Finder {
    /// Looks for `wanted` as typed, its spaces too.
    #[must_use]
    pub fn new(wanted: &str) -> Self {
        // a line break and an object (U+FFFC) are not text to be found
        if wanted.contains(['\n', '\u{fffc}']) {
            return Self::default();
        }
        Self {
            wanted: wanted.chars().filter_map(folded).collect(),
        }
    }

    /// Where it is in one row's text, in order and not overlapping. An accent
    /// written after its letter goes with it.
    #[must_use]
    pub fn in_row(&self, text: &str) -> Vec<Range<usize>> {
        let mut found = Vec::new();
        let Some(first) = self.wanted.first() else {
            return found;
        };
        let mut end = 0;
        for (from, c) in text.char_indices() {
            if from < end || folded(c) != Some(*first) {
                continue;
            }
            if let Some(len) = self.length_at(&text[from..]) {
                end = from + len;
                found.push(from..end);
            }
        }
        found
    }

    /// How many bytes of `text` it takes when `text` starts with it.
    fn length_at(&self, text: &str) -> Option<usize> {
        let mut wanted = self.wanted.iter();
        for (at, c) in text.char_indices() {
            let Some(c) = folded(c) else {
                continue;
            };
            match wanted.next() {
                None => return Some(at),
                Some(next) if *next != c => return None,
                Some(_) => {}
            }
        }
        wanted.next().is_none().then_some(text.len())
    }
}

#[cfg(test)]
/// The places of `wanted` in one row's text, as byte ranges on whole
/// characters, not overlapping, in order.
#[must_use]
fn matches(text: &str, wanted: &str) -> Vec<Range<usize>> {
    Finder::new(wanted).in_row(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found<'a>(text: &'a str, wanted: &str) -> Vec<&'a str> {
        matches(text, wanted)
            .into_iter()
            .map(|range| &text[range])
            .collect()
    }

    #[test]
    fn case_and_accents_do_not_count() {
        assert_eq!(
            found("Paris, PARIS and paris", "pARis"),
            ["Paris", "PARIS", "paris"]
        );
        assert_eq!(found("Un café à Évian", "cafe a evian"), ["café à Évian"]);
        assert_eq!(found("Un cafe a Evian", "café À ÉVIAN"), ["cafe a Evian"]);
        assert_eq!(found("Straße, Ångström", "angstrom"), ["Ångström"]);
        assert_eq!(found("Tiếng Việt", "tieng viet"), ["Tiếng Việt"]);
        assert_eq!(found("Οδός ΟΔΟΣ", "οδος"), ["Οδός", "ΟΔΟΣ"]);
        assert_eq!(found("Ёлка, Їжак", "елка"), ["Ёлка"]);
        assert_eq!(found("İstanbul", "istanbul"), ["İstanbul"]);
    }

    #[test]
    fn letters_that_are_not_accents_count() {
        assert!(found("Straße, œuvre, l’eau", "ss").is_empty());
        assert!(found("Straße, œuvre, l’eau", "oe").is_empty());
        assert!(found("Straße, œuvre, l’eau", "l'eau").is_empty());
    }

    #[test]
    fn an_accent_of_its_own_goes_with_its_letter() {
        assert_eq!(matches("cafe\u{301} noir", "café"), vec![0..6]);
        assert_eq!(found("cafe\u{301} noir", "e noir"), ["e\u{301} noir"]);
        assert_eq!(found("cafés", "cafe\u{301}"), ["café"]);
        assert!(found("cafe\u{301}", "\u{301}").is_empty());
    }

    #[test]
    fn matches_do_not_overlap() {
        assert_eq!(matches("aaaaa", "aa"), vec![0..2, 2..4]);
        assert_eq!(matches("aab", "ab"), vec![1..3]);
        assert!(matches("Shopping list", "").is_empty());
    }

    #[test]
    fn nothing_matches_a_line_break_or_an_object() {
        assert!(matches("one\ntwo", "one two").is_empty());
        assert!(matches("one\ntwo", "one\ntwo").is_empty());
        assert!(matches("a\u{fffc}b", "\u{fffc}").is_empty());
        assert!(matches("a\u{fffc}b", "ab").is_empty());
    }

    #[test]
    fn every_letter_is_in_the_table_once() {
        let table = letters();
        assert!(table.windows(2).all(|two| two[0].0 < two[1].0));
        assert!(table.iter().all(|(accented, plain)| {
            folded(*plain) == Some(*plain) && accented.to_lowercase().eq([*accented])
        }));
    }
}
