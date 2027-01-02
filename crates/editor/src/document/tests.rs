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
                        out.push_str(&item.sign());
                        match item.task {
                            Some(true) => out.push('x'),
                            Some(false) => out.push('o'),
                            None => {}
                        }
                    }
                    Level::Item(_) => out.push(' '),
                    Level::Callout(callout) => {
                        let _ = write!(out, "{{{}}}", callout.kind);
                    }
                    Level::Fold(_) => out.push('+'),
                }
            }
            match row.kind {
                Kind::Heading(depth) => out.push_str(&"#".repeat(depth.into())),
                Kind::Divider => out.push_str("---"),
                Kind::Block => out.push('|'),
                Kind::Math => out.push('$'),
                Kind::Code => {
                    let _ = write!(out, "`{}", row.language);
                }
                Kind::Cell { line, column } => {
                    let _ = write!(out, "{line}/{column}");
                }
                Kind::Title | Kind::Summary => out.push('!'),
                Kind::Paragraph | Kind::Source => {}
            }
            if row.kind != Kind::Divider {
                let _ = write!(out, "{:?}", row.rich.said());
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
            "\"\"",
            "\"One two\"",
            "\"three\"",
            "\"\"",
            "---",
            "\"\"",
            ">\"quoted\"",
            ">\"\"",
            ">>\"twice\"",
            "\"\""
        ]
    );
}

#[test]
fn reads_code() {
    assert_eq!(
        shape("```js\na\n\n  b\n```\n\n~~~\n~~~\n\n    in\n      deep\n\n- x\n  ```\n  y\n  ```"),
        [
            "`js\"a\\n\\n  b\"",
            "\"\"",
            "`\"\"",
            "\"\"",
            "`\"in\\n  deep\"",
            "\"\"",
            "-\"x\"",
            " `\"y\""
        ]
    );
    // set in as far as its fence is
    assert_eq!(shape("  ```\n  a\n    b\nc\n  ```"), ["`\"a\\n  b\\nc\""]);
    // to the end of the note when nothing closes it
    assert_eq!(shape("```\na\n\nb"), ["`\"a\\n\\nb\""]);
}

#[test]
fn reads_tables() {
    assert_eq!(
        shape("| a | **b** |\n|:--|:-:|\n| c \\| d | `e|f` |\n| g |\n\nx"),
        [
            "0/0\"a\"",
            "0/1\"b\"",
            "1/0\"c | d\"",
            "1/1\"e|f\"",
            "2/0\"g\"",
            "2/1\"\"",
            "\"\"",
            "\"x\""
        ]
    );
    assert_eq!(
        shape("| [[N\\|al]] |\n|-|\n| a<br>b |"),
        ["0/0\"al\"", "1/0\"a\\nb\""]
    );
}

#[test]
fn reads_callouts_and_sections() {
    assert_eq!(
        shape("> [!NOTE]- Two *words*\n> one\n>\n> - two\n\n> [!my-kind]\n\n> a [!note]"),
        [
            "{note}!\"Two words\"",
            "{note}\"one\"",
            "{note}\"\"",
            "{note}-\"two\"",
            "\"\"",
            "{my-kind}!\"\"",
            "\"\"",
            ">\"a [!note]\""
        ]
    );
    assert_eq!(
        shape(
            "<details open>\n<summary>S **b**</summary>\n\na\n\n<details>\n<summary>T</summary>\n\n```\n</details>\n```\n\n</details>\n\nb\n\n</details>\nc"
        ),
        [
            "+!\"S b\"",
            "+\"a\"",
            "+\"\"",
            "++!\"T\"",
            "++`\"</details>\"",
            "+\"\"",
            "+\"b\"",
            "\"c\""
        ]
    );
}

#[test]
fn reads_sections_and_callouts_in_what_holds_them() {
    assert_eq!(
        shape("> <details>\n> <summary>S</summary>\n>\n> a\n>\n> </details>\n>\n> b"),
        [">+!\"S\"", ">+\"a\"", ">\"\"", ">\"b\""]
    );
    assert_eq!(
        shape("- ```\n  x\n  ```\n\n  <details>\n  <summary>S</summary>\n  </details>\n\n- c"),
        ["-`\"x\"", " +!\"S\"", "-\"c\""]
    );
    // the fence of the item closes nothing under it
    assert_eq!(
        shape("- ```\n  x\n  ```\n\n<details>\n<summary>S</summary>\n\na\n\n</details>"),
        ["-`\"x\"", "\"\"", "+!\"S\"", "+\"a\""]
    );
    // the second can only be seen once the first line is not text any more
    assert_eq!(
        shape("> [!a]\n> 3. x\n> 4. > [!b] y"),
        ["{a}!\"\"", "{a}3.\"x\"", "{a}4.{b}!\"y\""]
    );
    assert_eq!(shape("> [!a] t\n> "), ["{a}!\"t\"", "{a}\"\""]);
}

#[test]
fn reads_the_files_of_windows() {
    let lines = "- a\n  b\n\n```js\nx\n\n y\n```\n\n    in\n\n| a |\n|-|\n| b |\n\n> [!tip] t\n> <b>\n> c\n\n$$\nx\n$$\n\n\n\n";
    let windows = lines.replace('\n', "\r\n");
    assert_eq!(shape(&windows), shape(lines));
    for row in 0..Document::new(lines).len() {
        let written = |source: &str| {
            let mut document = Document::new(source);
            document.rewrite(row, 0..0, &Rich::plain("x"));
            let draft = document.draft(row);
            document.redraft(row..row + 1, &[draft, Draft::nothing(Vec::new())]);
            document.source
        };
        assert_eq!(written(&windows), written(lines).replace('\n', "\r\n"));
    }
}

#[test]
fn reads_tabs_as_wide_as_they_are() {
    assert_eq!(
        shape("- a\n\t- b\n\t\t1.\tc\n\n\t\t\tmore\n\n\t```\n\tx\n\t\ty\n\t```\n-\td"),
        [
            "-\"a\"",
            " -\"b\"",
            "  1.\"c\"",
            "   \"more\"",
            " `\"x\\n\\ty\"",
            "-\"d\""
        ]
    );
}

#[test]
fn a_link_defined_apart_is_known_everywhere() {
    let source = "[a] and [b c]\n\n<details>\n<summary>[a]</summary>\n\n[B  c][]\n\n</details>\n\n| [a] |\n| --- |\n\n[a]: x.y\n\n[b c]: z \"t\"";
    let links = |document: &Document| -> Vec<String> {
        let runs = document.rows().flat_map(|row| row.rich.runs().to_vec());
        runs.filter_map(|(_, style)| Some(style.link?.url.clone()))
            .collect()
    };
    let mut document = Document::new(source);
    assert_eq!(links(&document), ["x.y", "z", "x.y", "z", "x.y"]);
    let at = source.find("x.y").unwrap();
    document.splice(at..at + 1, "w");
    assert_eq!(links(&document), ["w.y", "z", "w.y", "z", "w.y"]);
}

#[test]
fn reads_what_is_one_sign() {
    assert_eq!(
        shape("a[^1] [[N#H]] [[N|x]] :tada: `:tada:` \\[[N]]\n\n[^1]: the *text*"),
        [
            "\"a[1] N › H x 🎉 :tada: [[N]]\"",
            "\"\"",
            "[^1]:\"the text\""
        ]
    );
    let document =
        Document::new("![a b](<x y (1).png> \"t\"){width=320 crop=10,0,5,20.5 .c wrap=left}!");
    let row = document.row(0);
    assert_eq!(row.rich.text(), "\u{fffc}!");
    let atom = row.rich.runs()[0].1.atom.clone().unwrap();
    let crate::rich::Object::Image(image) = &atom.object else {
        panic!("{atom:?}")
    };
    assert_eq!((image.width, image.crop), (Some(320), [100, 0, 50, 205]));
    assert_eq!(
        image.write(),
        "![a b](<x y (1).png> \"t\"){width=320 wrap=left crop=10,0,5,20.5 .c}"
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
            "\"\"",
            "7.\"e\"",
            "8.\"f\"",
            "\"\"",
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
    assert_eq!(shape("a\n"), ["\"a\"", "\"\""]);
    assert_eq!(shape("a\n\nb"), ["\"a\"", "\"\"", "\"b\""]);
    assert_eq!(
        shape("a\n\n\n\nb\n\n"),
        ["\"a\"", "\"\"", "\"\"", "\"\"", "\"b\"", "\"\"", "\"\""]
    );
    assert_eq!(shape("\n\na"), ["\"\"", "\"\"", "\"a\""]);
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

/// What today's sample has, and the blocks it has none of.
const CORPUS: &str = concat!(
    include_str!("../../../../apps/client/src/editor/fixtures/corpus.md"),
    "\nA mark[^1] and :tada:.\n\n[^1]: Its text.\n\n<details open>\n<summary>Folded *title*</summary>\n\n",
    "Inside.\n\n- one\n- two\n\n<details>\n<summary></summary>\n\n```\n</details>\n```\n\n</details>\n\n</details>\n\nEnd\n",
);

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
fn a_letter_changes_only_the_markdown_of_its_row() {
    for corpus in [CORPUS.to_owned(), CORPUS.replace('\n', "\r\n")] {
        let document = Document::new(&*corpus);
        assert_eq!(document.source(), corpus);
        for index in 0..document.len() {
            let row = document.row(index);
            if !row.styled() && row.kind != Kind::Code {
                continue;
            }
            let end = row.rich.len();
            for at in [0, end] {
                let mut edited = document.clone();
                let typed = edited.rewrite(index, at..at, &Rich::plain("x"));
                let lines = document.lines_of(index);
                let after = corpus.len() - lines.end;
                // `---` right under words would make a heading of them
                let source = edited.source().replace("___", "---");
                assert_eq!(source[..lines.start], corpus[..lines.start], "row {index}");
                assert_eq!(
                    source[source.len() - after..],
                    corpus[lines.end..],
                    "row {index}"
                );
                let text = row.rich.text();
                let words = format!("{}x{}", &text[..at], &text[at..]);
                assert_eq!(edited.row(typed.row).rich.text(), words);
            }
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
        ("[[Note]] and [x]", "\\[\\[Note\\]\\] and \\[x\\]"),
        (":tada:", "\\:tada:"),
        ("```js", "\\`\\`\\`js"),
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

/// Whether a note reads in part, once `with` takes the place of `range`, as
/// it does when all of it is read.
fn part_is_whole(document: &mut Document, range: Range<usize>, with: &str) -> bool {
    let rows =
        |d: &Document| -> Vec<_> { d.rows.iter().map(|p| (p.base, p.row.clone())).collect() };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        document.splice(range, with);
        rows(document) == rows(&Document::new(document.source.clone()))
    }))
    .unwrap_or(false)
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
        "[a]: b.c\n",
        "[A]: d 't'\n",
        "[a]",
        "x [^1] [a [^2] b](c)",
        "\n[^1]: ",
        "\n<details>\n<summary>s</summary>\n\n",
        "\n\n</details>\n",
        "> [!tip] t\n",
        "\r\n",
        "- ```\n",
        "| [a] | [b][a] |\n| - | - |\n",
        "~~~\n",
        "\t",
        "<!--",
        "-->\n",
    ];
    let number =
        |name: &str, or: u64| std::env::var(name).map_or(or, |value| value.parse().unwrap());
    let mut dice = Dice(number("SEED", 3) * 2 + 1);
    for _ in 0..number("ROUNDS", 60) {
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
            let with = bits[dice.roll(bits.len())];
            let mut before = document.source.clone();
            if part_is_whole(&mut document, at..to.max(at), with) {
                continue;
            }
            // the same in a note without the lines that do not matter
            let (mut at, mut to, mut start) = (at, to.max(at), 0);
            while let Some(len) = before[start..].split_inclusive('\n').next().map(str::len) {
                let line = start..start + len;
                let mut less = before.clone();
                less.replace_range(line.clone(), "");
                let by = if line.end <= at { len } else { 0 };
                let apart = line.end <= at || line.start >= to;
                let mut document = Document::new(less.clone());
                if apart && !part_is_whole(&mut document, at - by..to - by, with) {
                    (before, at, to) = (less, at - by, to - by);
                } else {
                    start = line.end;
                }
            }
            panic!("{before:?}\n{:?} by {with:?}", &before[at..to]);
        }
    }
}
