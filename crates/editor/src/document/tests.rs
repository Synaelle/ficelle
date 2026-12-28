// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fmt::Write as _;

use super::*;
use crate::rich::Style;
use crate::row::Level;

/// The rows, short: what each is and says.
fn shape(source: &str) -> Vec<String> {
    Document::new(source)
        .rows()
        .map(|row| {
            let mut out = String::new();
            for level in &row.levels {
                match level {
                    Level::Quote => out.push('>'),
                    Level::Item(item) if item.first => {
                        out.push_str(&item.marker.write());
                        match item.task {
                            Some(true) => out.push('x'),
                            Some(false) => out.push('o'),
                            None => {}
                        }
                    }
                    Level::Item(_) => out.push(' '),
                }
            }
            match row.kind {
                Kind::Heading(depth) => out.push_str(&"#".repeat(depth.into())),
                Kind::Divider => out.push_str("---"),
                Kind::Block => out.push('|'),
                Kind::Paragraph => {}
            }
            if row.kind != Kind::Divider {
                let _ = write!(out, "{:?}", row.rich.text());
            }
            out
        })
        .collect()
}

#[test]
fn reads_what_a_note_is_made_of() {
    assert_eq!(
        shape("# Title\n\nOne *two*\nthree\n\n---\n\n> quoted\n>\n> > twice\n"),
        [
            "#\"Title\"",
            "\"One two\\nthree\"",
            "---",
            ">\"quoted\"",
            ">>\"twice\""
        ]
    );
}

#[test]
fn reads_lists() {
    assert_eq!(
        shape("- a\n  - b\n\n    more\n- [x] c\n- [ ] d\n- \n\n7. e\n8. f\n\n- - g\n  - h"),
        [
            "-\"a\"",
            " -\"b\"",
            "  \"more\"",
            "-x\"c\"",
            "-o\"d\"",
            "-\"\"",
            "7.\"e\"",
            "8.\"f\"",
            "--\"g\"",
            " -\"h\""
        ]
    );
}

#[test]
fn a_marker_alone_is_still_text() {
    assert_eq!(shape("-"), ["\"-\""]);
    assert_eq!(shape("#"), ["\"#\""]);
    assert_eq!(shape("# "), ["#\"\""]);
    assert_eq!(shape("- "), ["-\"\""]);
}

#[test]
fn keeps_empty_lines() {
    assert_eq!(shape(""), ["\"\""]);
    assert_eq!(shape("a\n"), ["\"a\""]);
    assert_eq!(shape("a\n\nb"), ["\"a\"", "\"b\""]);
    assert_eq!(shape("a\n\n\n\nb\n\n"), ["\"a\"", "\"\"", "\"b\"", "\"\""]);
    assert_eq!(shape("\n\na"), ["\"\"", "\"a\""]);
    assert_eq!(shape("a\n\n&nbsp;\n\nb"), ["\"a\"", "\"\"", "\"b\""]);
}

#[test]
fn shows_a_space_just_typed() {
    assert_eq!(shape("one "), ["\"one \""]);
    assert_eq!(shape("- one "), ["-\"one \""]);
    assert_eq!(shape("# one "), ["#\"one \""]);
}

#[test]
fn leaves_the_marks_out_and_keeps_their_places() {
    let source = "a\\*b &amp; **bold *both*** `x` <b>";
    let document = Document::new(source);
    let row = document.row(0);
    assert_eq!(row.rich.text(), "a*b & bold both x <b>");
    for piece in &row.pieces {
        assert_eq!(
            &source[piece.source..piece.source + piece.shown.len()],
            &row.rich.text()[piece.shown.clone()]
        );
    }
}

const CORPUS: &str = include_str!("../../../../apps/client/src/editor/fixtures/corpus.md");

/// Every row written again says the same.
#[test]
fn a_note_written_again_reads_the_same() {
    let document = Document::new(CORPUS);
    for index in 0..document.len() {
        let mut again = document.clone();
        let row = document.row(index).clone();
        again.redraft(index..index + 1, &[document.draft(index)]);
        assert_eq!(shape(CORPUS), shape(again.source()), "row {index}");
        if row.styled() {
            let mut again = document.clone();
            again.rewrite(index, 0..row.rich.len(), &row.rich);
            assert!(
                again.row(index).rich.reads_as(&row.rich),
                "{:?}\n{:?}",
                again.row(index).rich,
                row.rich
            );
            assert_eq!(shape(CORPUS), shape(again.source()), "row {index}");
        }
    }
}

#[test]
fn typing_touches_nothing_else() {
    let source = "* one   \n* two **bold** and __bold__ too\n\n\n\nSetext\n======\n";
    let mut document = Document::new(source);
    document.rewrite(1, 3..3, &Rich::plain("!"));
    assert_eq!(
        document.source(),
        "* one   \n* two! **bold** and __bold__ too\n\n\n\nSetext\n======\n"
    );
}

#[test]
fn signs_typed_as_text_stay_text() {
    for (typed, written) in [
        ("5*3 and 4*2", "5\\*3 and 4\\*2"),
        ("2 * 3", "2 * 3"),
        ("snake_case_name", "snake_case_name"),
        ("# no", "\\# no"),
        ("1. no", "1\\. no"),
        ("- no", "\\- no"),
        ("a <b> c", "a \\<b> c"),
        ("[[Note]] and [x]", "[[Note]] and [x]"),
        ("C:\\*", "C:\\\\\\*"),
        ("https://a.org/b_c_d", "https://a.org/b_c_d"),
    ] {
        let mut document = Document::new("");
        document.rewrite(0, 0..0, &Rich::plain(typed));
        assert_eq!(document.row(0).rich.text(), typed);
        assert_eq!(document.source(), written);
    }
}

#[test]
fn styles_are_written_with_marks() {
    let mut document = Document::new("one two three");
    let bold = |style: &mut Style| style.bold = true;
    let row = document.row(0).rich.clone();
    document.rewrite(0, 4..8, &row.slice(4..8).restyled(0..4, bold));
    assert_eq!(document.source(), "one **two** three");
    let row = document.row(0).rich.clone();
    document.rewrite(0, 0..13, &row.restyled(0..13, |style| style.italic = true));
    assert_eq!(document.source(), "*one **two** three*");
}

/// A small generator, the same run every time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % sides as u64).unwrap()
    }
}

/// Reading only what a change touches gives what reading it all does.
#[test]
fn reading_a_part_is_reading_the_whole() {
    let bits = [
        "```\n",
        "\n",
        "\n\n",
        "- ",
        "> ",
        "x",
        "**",
        "# ",
        "1. ",
        "    ",
        "|a|b|\n|-|-|\n",
        "---\n",
        "<div>\n",
        "$$\n",
    ];
    let mut dice = Dice(7);
    for _ in 0..60 {
        let mut document = Document::new(CORPUS);
        for _ in 0..25 {
            let mut at = dice.roll(document.source.len() + 1);
            while !document.source.is_char_boundary(at) {
                at -= 1;
            }
            let mut to = (at + dice.roll(12)).min(document.source.len());
            while !document.source.is_char_boundary(to) {
                to -= 1;
            }
            document.splice(at..to.max(at), bits[dice.roll(bits.len())]);
            let whole = Document::new(document.source.clone());
            let rows = |d: &Document| {
                d.rows
                    .iter()
                    .map(|p| (p.base, p.row.clone()))
                    .collect::<Vec<_>>()
            };
            let (part, whole) = (rows(&document), rows(&whole));
            let differs = part.iter().zip(&whole).position(|(a, b)| a != b);
            assert_eq!(
                differs,
                None,
                "{:#?}\n{:#?}",
                part[differs.unwrap()],
                whole[differs.unwrap()]
            );
            assert_eq!(part.len(), whole.len());
        }
    }
}
