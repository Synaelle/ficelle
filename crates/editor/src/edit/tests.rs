// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

/// Opens `marked`, where `|` is the caret and `‹` and `›` the ends of what
/// is selected, counted in what is shown.
fn open(marked: &str) -> Editing {
    let source: String = marked
        .chars()
        .filter(|c| !matches!(c, '|' | '‹' | '›'))
        .collect();
    let shown = Document::new(marked.to_owned());
    let mut editing = Editing::new(source);
    let mut found = Vec::new();
    for (row, words) in shown.rows().enumerate() {
        let text = words.rich.text();
        for (at, sign) in text.match_indices(['|', '‹', '›']) {
            let before: usize = text[..at]
                .chars()
                .filter(|c| !matches!(c, '|' | '‹' | '›'))
                .map(char::len_utf8)
                .sum();
            found.push((sign.to_owned(), Place { row, at: before }));
        }
    }
    match found.as_slice() {
        [(_, caret)] => editing.select(*caret, *caret),
        [(_, from), (_, to)] => editing.select(*from, *to),
        _ => panic!("no caret in {marked:?}"),
    }
    editing
}

fn typed(editing: &mut Editing, text: &str) {
    for sign in text.chars() {
        match sign {
            '\n' => editing.enter(),
            sign => editing.insert(&sign.to_string()),
        }
    }
}

/// The Markdown with the caret in it.
fn after(marked: &str, change: impl FnOnce(&mut Editing)) -> String {
    let mut editing = open(marked);
    let before = editing.document().source().to_owned();
    let selection = editing.selection();
    change(&mut editing);
    let out = editing.document().source().to_owned();
    // every change can be taken back and made again
    while editing.undo() {}
    assert_eq!(editing.document().source(), before);
    if out != before {
        assert_eq!(editing.selection(), selection);
    }
    while editing.redo() {}
    assert_eq!(editing.document().source(), out);
    out
}

#[test]
fn types_a_note() {
    let mut editing = Editing::new("");
    typed(
        &mut editing,
        "# Shopping\nFor *tonight* and **the week**:\n- milk\neggs\n\n1. one\n2nd\n\n[ ] call\ndone\n\n> said\n\nend",
    );
    assert_eq!(
        editing.document().source(),
        "# Shopping\n\nFor *tonight* and **the week**:\n\n- milk\n- eggs\n\n1. one\n2. 2nd\n\n- [ ] call\n- [ ] done\n\n> said\n\nend"
    );
}

#[test]
fn bold_goes_on_over_spaces() {
    let mut editing = Editing::new("");
    editing.toggle(Mark::Bold);
    typed(&mut editing, "two words ");
    assert_eq!(editing.document().source(), "**two words** ");
    editing.toggle(Mark::Bold);
    typed(&mut editing, "then");
    assert_eq!(editing.document().source(), "**two words** then");
}

#[test]
fn enter_parts_a_row() {
    assert_eq!(after("one| two", Editing::enter), "one\n\ntwo");
    assert_eq!(after("**one| two**", Editing::enter), "**one**\n\n**two**");
    assert_eq!(after("# one| two", Editing::enter), "# one\n\ntwo");
    assert_eq!(after("# |one", Editing::enter), "\n\n# one");
    assert_eq!(after("- one|\n- two", Editing::enter), "- one\n- \n- two");
    assert_eq!(
        after("1. one|\n2. two", Editing::enter),
        "1. one\n2. \n3. two"
    );
    assert_eq!(after("- [x] one|", Editing::enter), "- [x] one\n- [ ] ");
    assert_eq!(
        after("- a\n  - b|\n- c", Editing::enter),
        "- a\n  - b\n  - \n- c"
    );
    assert_eq!(after("> one|", Editing::enter), "> one\n>\n> ");
}

#[test]
fn enter_on_nothing_leaves_the_list() {
    let twice = |editing: &mut Editing| {
        editing.enter();
        editing.enter();
    };
    assert_eq!(after("- one|", twice), "- one\n\n");
    assert_eq!(after("- a\n  - b|", twice), "- a\n  - b\n- ");
    assert_eq!(after("> one|", twice), "> one\n\n");
}

#[test]
fn backspace_takes_off_one_thing_at_a_time() {
    let back = |editing: &mut Editing| editing.backspace(false);
    assert_eq!(after("# |one", back), "one");
    assert_eq!(after("- |one", back), "one");
    assert_eq!(after("- a\n- |b\n- c", back), "- a\n\nb\n\n- c");
    assert_eq!(after("- a\n  - |b", back), "- a\n- b");
    assert_eq!(after("> |one", back), "one");
    assert_eq!(after("one\n\n|two", back), "onetwo");
    assert_eq!(after("one\n\n\n\n|two", back), "one\n\ntwo");
    assert_eq!(after("one\n\n---\n\n|two", back), "one\n\ntwo");
    assert_eq!(after("- a\n\n|two", back), "- atwo");
    assert_eq!(after("**a|** b", back), "b");
}

#[test]
fn erases_over_rows() {
    let back = |editing: &mut Editing| editing.backspace(false);
    assert_eq!(
        after("on‹e\n\n- two\n- th›ree\n- four", back),
        "onree\n\n- four"
    );
    assert_eq!(after("- a‹a\n- b›b\n  - c", back), "- ab\n  - c");
    assert_eq!(after("**o‹ne** *tw›o*", back), "**o***o*");
    assert_eq!(after("‹one\n\ntwo›", back), "");
}

#[test]
fn a_line_break_at_the_end_waits_for_words() {
    let mut editing = open("one|\n\ntwo");
    editing.line_break();
    assert_eq!(editing.document().source(), "one\n\ntwo");
    assert_eq!(editing.document().row(0).rich.text(), "one\n");
    typed(&mut editing, "x");
    assert_eq!(editing.document().source(), "one  \nx\n\ntwo");
    editing.line_break();
    let two = Place { row: 1, at: 0 };
    editing.select(two, two);
    assert_eq!(editing.document().row(0).rich.text(), "one\nx");
}

#[test]
fn typing_over_a_word_keeps_the_space_after_it() {
    let over = |editing: &mut Editing| typed(editing, "new");
    assert_eq!(after("- ‹one› item", over), "- new item");
    assert_eq!(after("‹**one**› item", over), "**new** item");
    assert_eq!(after("a ‹one› item", over), "a new item");
}

#[test]
fn joins_with_delete() {
    let on = |editing: &mut Editing| editing.delete(false);
    assert_eq!(after("one|\n\ntwo", on), "onetwo");
    assert_eq!(after("one|\n\n\n\ntwo", on), "one\n\ntwo");
    assert_eq!(after("- a|\n- b", on), "- ab");
}

#[test]
fn moves_items_in_and_out() {
    let on = |editing: &mut Editing| assert!(editing.indent());
    let out = |editing: &mut Editing| assert!(editing.outdent());
    assert_eq!(after("- a\n- |b\n- c", on), "- a\n  - b\n- c");
    assert_eq!(after("- |a\n- b", on), "- a\n- b");
    assert_eq!(after("1. a\n2. |b\n3. c", on), "1. a\n   1. b\n2. c");
    assert_eq!(after("- a\n  - |b\n  - c", out), "- a\n- b\n  - c");
    assert_eq!(after("- a\n- ‹b\n- c›", on), "- a\n  - b\n  - c");
}

#[test]
fn makes_and_unmakes_lists() {
    let list = |list| move |editing: &mut Editing| editing.toggle_list(list);
    assert_eq!(after("‹one\n\ntwo›", list(List::Bullets)), "- one\n- two");
    assert_eq!(after("‹one\n\ntwo›", list(List::Numbers)), "1. one\n2. two");
    assert_eq!(after("- ‹one\n- two›", list(List::Bullets)), "one\n\ntwo");
    assert_eq!(
        after("- ‹one\n- two›", list(List::Tasks)),
        "- [ ] one\n- [ ] two"
    );
    assert_eq!(after("- [x] |one", list(List::Bullets)), "- one");
    assert_eq!(
        after("- ‹one\n- two›", list(List::Numbers)),
        "1. one\n2. two"
    );
    assert_eq!(after("- [ ] |one", |editing| editing.tick(0)), "- [x] one");
}

#[test]
fn styles_what_is_selected() {
    let mark = |mark| move |editing: &mut Editing| editing.toggle(mark);
    assert_eq!(
        after("one ‹two› three", mark(Mark::Bold)),
        "one **two** three"
    );
    assert_eq!(
        after("one **‹two›** three", mark(Mark::Bold)),
        "one two three"
    );
    assert_eq!(
        after("‹one **two** three›", mark(Mark::Italic)),
        "*one **two** three*"
    );
    assert_eq!(
        after("‹one\n\n- two›", mark(Mark::Bold)),
        "**one**\n\n- **two**"
    );
    assert_eq!(after("a **‹b›c**", mark(Mark::Bold)), "a b**c**");
}

#[test]
fn links() {
    let link = |url: &'static str| move |editing: &mut Editing| editing.set_link(url);
    assert_eq!(
        after("see ‹this›", link("example.org")),
        "see [this](https://example.org)"
    );
    assert_eq!(after("see [th|is](https://a.b)", link("")), "see this");
    assert_eq!(
        after("see [th|is](https://a.b)", link("/c d")),
        "see [this](</c d>)"
    );
    assert_eq!(
        after("see |", link("example.org")),
        "see https://example.org"
    );
    // what is typed after a link is not in it
    assert_eq!(
        after("[a|](https://a.b)", |editing| editing.insert("b")),
        "[a](https://a.b)b"
    );
}

#[test]
fn backspace_gives_back_what_was_typed() {
    let mut editing = Editing::new("");
    typed(&mut editing, "# ");
    assert_eq!(editing.document().row(0).kind, Kind::Heading(1));
    editing.backspace(false);
    assert_eq!(editing.document().row(0).rich.text(), "# ");
    assert_eq!(editing.document().row(0).kind, Kind::Paragraph);
}

#[test]
fn undoes_a_word_at_a_time() {
    let mut editing = Editing::new("");
    typed(&mut editing, "one two three");
    editing.undo();
    assert_eq!(editing.document().source(), "one two ");
    editing.undo();
    editing.undo();
    assert_eq!(editing.document().source(), "");
    assert!(!editing.undo());
}

const CORPUS: &str = include_str!("../../../../apps/client/src/editor/fixtures/corpus.md");

/// Whatever is done, what is shown is what the Markdown says, the caret is
/// in it, and it can all be taken back.
#[test]
fn nothing_breaks_a_note() {
    let mut seed: u64 = 11;
    let mut roll = |sides: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % sides as u64).unwrap()
    };
    let words = [
        "a", " ", "*", "**", "_", "`", "[", "]", "#", "-", "1.", ">", "é", "\\", "&", "<b>", "~~",
        "$", "|",
    ];
    let rounds = std::env::var("ROUNDS").map_or(40, |rounds| rounds.parse().unwrap());
    for _ in 0..rounds {
        let mut editing = Editing::new(CORPUS);
        for _ in 0..60 {
            let place = |roll: &mut dyn FnMut(usize) -> usize| {
                let row = roll(editing.document().len());
                Place {
                    row,
                    at: roll(editing.document().row(row).rich.len() + 1),
                }
            };
            let head = place(&mut roll);
            let anchor = if roll(3) == 0 { place(&mut roll) } else { head };
            editing.select(anchor, head);
            let before = editing.document().source().to_owned();
            let done = roll(17);
            match done {
                0 => editing.enter(),
                1 => editing.backspace(false),
                2 => editing.delete(true),
                3 => drop(editing.indent()),
                4 => drop(editing.outdent()),
                5 => editing.toggle_list(List::Bullets),
                6 => editing.toggle_list(List::Numbers),
                7 => editing.toggle_list(List::Tasks),
                8 => editing.toggle(Mark::Bold),
                9 => editing.toggle(Mark::Italic),
                10 => editing.toggle(Mark::Code),
                11 => editing.toggle_heading(2),
                12 => editing.set_link("https://example.org/a"),
                13 => editing.line_break(),
                14 => editing.toggle_quote(),
                _ => {
                    for _ in 0..4 {
                        editing.insert(words[roll(words.len())]);
                    }
                }
            }
            let document = editing.document();
            let again = Document::new(document.source());
            if document.open_line.is_none() {
                for (part, whole) in document.rows().zip(again.rows()) {
                    assert_eq!(part, whole, "{done}");
                }
            }
            assert!(
                document.open_line.is_some() || document.rows().eq(again.rows()),
                "{done} at {anchor:?} {head:?}\n{before}\n=====\n{}",
                document.source()
            );
            for place in [editing.selection().anchor, editing.selection().head] {
                assert!(
                    place.row < document.len(),
                    "{done}: the caret is past the note"
                );
                let text = document.row(place.row).rich.text();
                assert!(
                    text.is_char_boundary(place.at),
                    "{done} at {anchor:?} {head:?}: {place:?} in {text:?}\n{before}"
                );
            }
        }
        while editing.undo() {}
        assert_eq!(editing.document().source(), CORPUS);
    }
}
