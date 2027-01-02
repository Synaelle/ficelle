// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::row::Align;

/// Opens `marked`, where `|` is the caret and `‹` and `›` the ends of what
/// is selected, counted in what is shown. With a table, `¦` is the caret.
fn open(marked: &str) -> Editing {
    let table = marked.contains('¦') || marked.contains("| ---");
    let caret = if table { '¦' } else { '|' };
    let source: String = marked
        .chars()
        .filter(|c| *c != caret && !matches!(c, '‹' | '›'))
        .collect();
    let shown = Document::new(marked.to_owned());
    let mut editing = Editing::new(source);
    let mut found = Vec::new();
    for (row, words) in shown.rows().enumerate() {
        let text = words.rich.text();
        for (at, sign) in text.match_indices([caret, '‹', '›']) {
            let before: usize = text[..at]
                .chars()
                .filter(|c| *c != caret && !matches!(c, '‹' | '›'))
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
        "# Shopping\nFor *tonight* and **the week**:\n- milk\n- eggs\n\n1. one\n2. 2nd\n\n- [ ] call\n- [ ] done\n\n> said\n\nend"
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
    assert_eq!(after("one| two", Editing::enter), "one\ntwo");
    assert_eq!(after("**one| two**", Editing::enter), "**one**\n**two**");
    assert_eq!(after("# one| two", Editing::enter), "# one\ntwo");
    assert_eq!(after("# |one", Editing::enter), "\n# one");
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
    assert_eq!(after("> one|", Editing::enter), "> one\n> ");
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
    assert_eq!(after("- a\n- |b\n- c", back), "- a\n\nb\n- c");
    assert_eq!(after("- a\n  - |b", back), "- a\n- b");
    assert_eq!(after("> |one", back), "one");
    assert_eq!(after("one\n\n|two", back), "one\ntwo");
    assert_eq!(after("one\n\n\n\n|two", back), "one\n\n\ntwo");
    assert_eq!(after("one\n\n---\n\n|two", back), "one\n\n---\ntwo");
    assert_eq!(after("- a\n\n|two", back), "- atwo");
    assert_eq!(after("- a\n\n\n|two", back), "- a\n\ntwo");
    assert_eq!(after("**a|** b", back), "b");
}

#[test]
fn erases_over_rows() {
    let back = |editing: &mut Editing| editing.backspace(false);
    assert_eq!(
        after("on‹e\n\n- two\n- th›ree\n- four", back),
        "onree\n- four"
    );
    assert_eq!(after("- a‹a\n- b›b\n  - c", back), "- ab\n  - c");
    assert_eq!(after("**o‹ne** *tw›o*", back), "**o***o*");
    assert_eq!(after("‹one\n\ntwo›", back), "");
}

#[test]
fn a_line_break_at_the_end_waits_for_words() {
    let mut editing = open("one|\n\ntwo");
    editing.line_break();
    assert_eq!(editing.document().source(), "one\n\n\ntwo");
    assert_eq!(editing.document().row(0).rich.text(), "one");
    // code can have an empty last line, so there it is one
    let mut code = editing.clone();
    code.toggle_code_block();
    code.enter();
    assert_eq!(code.document().source(), "one\n```\n\n\n```\n\ntwo");
    typed(&mut editing, "x");
    assert_eq!(editing.document().source(), "one\nx\n\ntwo");
    editing.line_break();
    let two = Place { row: 1, at: 0 };
    editing.select(two, two);
    assert_eq!(editing.document().row(0).rich.text(), "one");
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
    assert_eq!(after("one|\n\ntwo", on), "one\ntwo");
    assert_eq!(after("one|\n\n\n\ntwo", on), "one\n\n\ntwo");
    assert_eq!(after("- a|\n- b", on), "- ab");
    assert_eq!(after("- a|\n\ntwo", on), "- atwo");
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
    assert_eq!(
        after("- [ ] one\n\n  |two", |editing| editing.tick(1)),
        "- [x] one\n\n  two"
    );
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

const TABLE: &str = "| a | b |\n| --- | --- |\n| ¦c | d |";

#[test]
fn goes_through_a_table() {
    let mut editing = open(TABLE);
    typed(&mut editing, "x|");
    assert_eq!(
        editing.document().source(),
        "| a | b |\n| --- | --- |\n| x\\|c | d |"
    );
    editing.next_cell(false);
    typed(&mut editing, "new");
    editing.line_break();
    typed(&mut editing, "line");
    editing.next_cell(false);
    typed(&mut editing, "e");
    assert_eq!(
        editing.document().source(),
        "| a | b |\n| --- | --- |\n| x\\|c | new<br>line |\n| e | |"
    );
}

#[test]
fn changes_a_table() {
    let add = |side| move |editing: &mut Editing| assert!(editing.add(side));
    assert_eq!(
        after(TABLE, add(Side::Right)),
        "| a | | b |\n| --- | --- | --- |\n| c | | d |"
    );
    assert_eq!(
        after(TABLE, add(Side::Above)),
        "| a | b |\n| --- | --- |\n| | |\n| c | d |"
    );
    assert_eq!(
        after(TABLE, |e| assert!(e.delete_columns())),
        "| b |\n| --- |\n| d |"
    );
    assert_eq!(
        after(TABLE, |e| assert!(e.delete_lines())),
        "| a | b |\n| --- | --- |"
    );
    assert_eq!(after(TABLE, |e| assert!(e.delete_table())), "");
    assert_eq!(
        after(TABLE, |e| assert!(e.align(Align::Right))),
        "| a | b |\n| ---: | --- |\n| c | d |"
    );
    // a line that was too short is filled in when it is written in
    assert_eq!(
        after("| a | b |\n|-|-|\n| ¦c |", |e| {
            e.insert("d");
            e.next_cell(false);
            e.insert("e");
        }),
        "| a | b |\n| --- | --- |\n| dc | e |"
    );
    assert_eq!(
        after("> one|", Editing::insert_table),
        "> one\n> | | | |\n> | --- | --- | --- |\n> | | | |\n> | | | |"
    );
}

#[test]
fn erases_over_a_table() {
    let back = |editing: &mut Editing| editing.backspace(false);
    let table = |cells: [&str; 4]| {
        let [a, b, c, d] = cells;
        format!("| {a} | {b} |\n| --- | --- |\n| {c} | {d} |")
    };
    assert_eq!(
        after(&table(["‹a", "b", "c›", "d"]), back),
        "| | b |\n| --- | --- |\n| | d |"
    );
    assert_eq!(after(&table(["‹a", "b", "c", "d›"]), back), "");
    let around = format!("on‹e\n\n{}\n\nt›wo", table(["a", "b", "c", "d"]));
    assert_eq!(after(&around, back), "onwo");
    let into = format!("on‹e\n\n{}\n\ntwo", table(["a", "b›", "c", "d"]));
    assert_eq!(
        after(&into, back),
        format!("on\n{}\n\ntwo", "| | |\n| --- | --- |\n| c | d |")
    );
    // the first one selects it, the second takes it away
    let under = format!("{}\n\n¦two", table(["a", "b", "c", "d"]));
    let mut editing = open(&under);
    editing.backspace(false);
    assert_eq!(editing.document().source(), under.replace('¦', ""));
    editing.backspace(false);
    assert_eq!(editing.document().source(), "\n\ntwo");
}

#[test]
fn writes_code() {
    let mut editing = Editing::new("");
    typed(&mut editing, "```c++\nif x {\n  y\nz");
    assert_eq!(editing.document().source(), "```c++\nif x {\n  y\n  z\n```");
    editing.line_break();
    typed(&mut editing, "end");
    assert_eq!(
        editing.document().source(),
        "```c++\nif x {\n  y\n  z\n```\nend"
    );
    let enter = |editing: &mut Editing| editing.enter();
    assert_eq!(after("```\na\n\n|\n```\n", enter), "```\na\n```\n\n");
    let back = |editing: &mut Editing| editing.backspace(false);
    assert_eq!(after("```js\n|a\n\n*b*\n```", back), "a\n\n\\*b*");
    assert_eq!(
        after("- ```\n  a|\n  ```", |e| e.insert("b")),
        "- ```\n  ab\n  ```"
    );
    // a fence typed inside asks for a longer one around
    assert_eq!(
        after("```\na\n|\n```", |e| typed(e, "```")),
        "````\na\n```\n````"
    );
    assert_eq!(
        after("‹one\n\n**two**›", Editing::toggle_code_block),
        "```\none\n\ntwo\n```"
    );
    assert_eq!(
        after("```\n|a\n```", |e| e.set_language(0, "rust")),
        "```rust\na\n```"
    );
}

#[test]
fn writes_in_callouts_and_sections() {
    let enter = |editing: &mut Editing| editing.enter();
    let twice = |editing: &mut Editing| {
        editing.enter();
        editing.enter();
    };
    let back = |editing: &mut Editing| editing.backspace(false);
    assert_eq!(after("> [!note] a|", enter), "> [!note] a\n> ");
    assert_eq!(after("> [!note]|", |e| e.insert("x")), "> [!note] x");
    assert_eq!(
        after("> [!note] a\n> b|\n\nc", twice),
        "> [!note] a\n> b\n\n\n\nc"
    );
    assert_eq!(after("> [!note] |a\n> b", back), "> a\n> b");
    assert_eq!(after("> [!note] a\n> |b", back), "> [!note] ab");
    assert_eq!(after("on‹e\n\n> [!note] a›b\n> c", back), "onb\n> c");
    let section = |body: &str| format!("<details>\n<summary>a</summary>\n\n{body}\n\n</details>");
    assert_eq!(after(&section("b|"), enter), section("b\n"));
    assert_eq!(after(&section("b|"), twice), section("b") + "\n\n");
    assert_eq!(
        after(&(section("b|") + "\n\nc"), twice),
        section("b") + "\n\n\n\nc"
    );
    assert_eq!(
        after(
            "<details>\n<summary>|a</summary>\n\nb\n\n</details>\n\nc",
            back
        ),
        "a\nb\n\nc"
    );
}

#[test]
fn pastes_markdown() {
    let paste = |source: &'static str| move |editing: &mut Editing| editing.paste_markdown(source);
    assert_eq!(after("a|b", paste("**x** y")), "a**x** yb");
    assert_eq!(after("a|b", paste("one\n\n- two")), "aone\n\n- two\n\nb");
    assert_eq!(after("|", paste("# t\n\n1. a\n2. b")), "# t\n\n1. a\n2. b");
    assert_eq!(after("> a|", paste("- x\n- y")), "> a\n> - x\n> - y");
    assert_eq!(
        after(TABLE, paste("one\n\n**two**")),
        "| a | b |\n| --- | --- |\n| one<br>**two**c | d |"
    );
    assert_eq!(
        after("```\n|\n```", paste("# x\n- y")),
        "```\n# x\n- y\n```"
    );
    assert_eq!(after("- a\n\n  b|c", paste("# x")), "- a\n\n  bxc");
}

/// Words that are only words by themselves are not always where they go.
#[test]
fn words_stay_words_where_they_are_put() {
    let type_ = |text: &'static str| move |editing: &mut Editing| typed(editing, text);
    let back = |editing: &mut Editing| editing.backspace(false);
    assert_eq!(after("> |a", type_("[!note]")), "> \\[!note\\]a");
    assert_eq!(after("- |a", |e| e.paste("[ ] ")), "- \\[ \\] a");
    assert_eq!(after("one\n\n> -|-\n\ntwo", back), "one\n\n> -\n\ntwo");
    // a line of signs under one with bars makes a table
    let mut editing = Editing::new("a|b\nx-|-");
    let place = |at| Place { row: 1, at };
    editing.select(place(0), place(1));
    editing.backspace(false);
    assert_eq!(editing.document().source(), "a|b\n\\-|-");
    assert_eq!(after("# a| #b", Editing::enter), "# a\n#b");
    assert_eq!(after("# a| b", type_(" #")), "# a # b");
    assert_eq!(after("# a|", type_(" #")), "# a \\#");
    // a divider in an item of dashes is no divider of its own
    assert_eq!(
        after("- a\n* |---", |e| e.toggle_list(List::Tasks)),
        "- a\n* ---"
    );
}

/// Markdown has no empty line in an item, nor between two lists that would be
/// one: a space holds its place.
#[test]
fn empty_lines_are_kept_where_markdown_drops_them() {
    let enter = |editing: &mut Editing| editing.enter();
    let back = |editing: &mut Editing| editing.backspace(false);
    assert_eq!(after("- a\n- |\n- c", back), "- a\n\n&nbsp;\n\n- c");
    assert_eq!(after("- ‹a›\n\n  b", back), "- &nbsp;\n\n  b");
    assert_eq!(after("> [!note] a|\n> b", enter), "> [!note] a\n> \n> b");
}

#[test]
fn what_is_in_an_item_follows_it() {
    let back = |editing: &mut Editing| editing.backspace(false);
    let list = |list| move |editing: &mut Editing| editing.toggle_list(list);
    // one whose first line goes is still an item
    assert_eq!(after("a\n\n\n\n- ‹b\n\n  ›c", back), "a\n\n\n\n- c");
    assert_eq!(
        after("- |a\n\n  ```\n  x\n  ```", list(List::Numbers)),
        "1. a\n\n   ```\n   x\n   ```"
    );
    assert_eq!(
        after("- a\n\n  > |b\n\n  c", list(List::Bullets)),
        "- a\n\n  > - b\n\n  c"
    );
    assert_eq!(
        after("- a\n  - |b\n\n    c", |e| assert!(e.outdent())),
        "- a\n- b\n\n  c"
    );
    // the item goes, whichever of its lines the caret is on
    assert_eq!(after("- a\n\n  |b\n- c", list(List::Bullets)), "a\nb\n- c");
    assert_eq!(
        after("- |a\n\n  > b", Editing::toggle_quote),
        "> - a\n>\n>   > b"
    );
}

#[test]
fn quotes_go_inside_what_holds_the_line() {
    assert_eq!(
        after("> [!note] t\n> |a\n>\n> b", Editing::toggle_quote),
        "> [!note] t\n> > a\n>\n> b"
    );
    let section = |body: &str| format!("<details>\n<summary>s</summary>\n\n{body}\n\n</details>");
    assert_eq!(after(&section("|a"), Editing::toggle_quote), section("> a"));
    assert_eq!(after(&section("> |a"), Editing::toggle_quote), section("a"));
    assert_eq!(
        after(
            "<details>\n<summary>|s</summary>\n\na\n\n</details>",
            Editing::toggle_quote
        ),
        "> <details>\n> <summary>s</summary>\n>\n> a\n>\n> </details>"
    );
    assert_eq!(after(TABLE, Editing::toggle_quote), TABLE.replace('¦', ""));
}

#[test]
fn spaces_are_typed_between_the_words_of_a_cell() {
    assert_eq!(
        after("| a |\n| --- |\n| ¦ |", |e| typed(e, "one two  three ")),
        "| a |\n| --- |\n| one two three |"
    );
    assert_eq!(
        after("<details>\n<summary>a|</summary>\n\n</details>", |e| typed(
            e,
            " b </summary>"
        )),
        "<details>\n<summary>a b &lt;/summary></summary>\n\n</details>"
    );
    // only the cell that is typed in, however its table is written
    assert_eq!(
        after("a|b|c\n-|-|-\n¦d|e", |e| e.insert("x")),
        "a|b|c\n-|-|-\nxd|e"
    );
}

#[test]
fn a_table_goes_where_the_caret_is() {
    let table = "| | | |\n| --- | --- | --- |\n| | | |\n| | | |";
    let put = Editing::insert_table;
    assert_eq!(after("one| two", put), format!("one\n{table}\n\ntwo"));
    assert_eq!(after("|one", put), format!("{table}\n\none"));
    assert_eq!(
        after("- one|\n- two", put),
        format!("- one\n\n{}\n- two", set_in(table))
    );
    assert_eq!(
        after("<details>\n<summary>|s</summary>\n\na\n\n</details>", put),
        format!("<details>\n<summary>s</summary>\n\n{table}\n\na\n\n</details>")
    );
}

fn set_in(text: &str) -> String {
    let lines: Vec<_> = text.lines().map(|line| format!("  {line}")).collect();
    lines.join("\n")
}

#[test]
fn markdown_shown_as_written_is_left_whole() {
    let back = |editing: &mut Editing| editing.backspace(false);
    let on = |editing: &mut Editing| editing.delete(false);
    let math = "$$\nx\n$$\n\n|a";
    assert_eq!(after(math, back), math.replace('|', ""));
    assert_eq!(after("a|\n\n$$\nx\n$$", on), "a\n\n$$\nx\n$$");
    assert_eq!(
        after("$$\nx\n$$\n\n\n\n|\n\na", back),
        "$$\nx\n$$\n\n\n\n\na"
    );
    // what stands for something is spelled out in code
    assert_eq!(
        after("a ![b](c.png) [[N]]|", Editing::toggle_code_block),
        "```\na ![b](c.png) [[N]]\n```"
    );
}

#[test]
fn bold_all_is_one_change_of_each_row() {
    let source = "a\n\n- b\n- *c*\n\n| d | e |\n| --- | --- |\n| f |\n\n`g`\n\nh [i](j)\n\nk\n\nl";
    let bold = |editing: &mut Editing| {
        editing.select_all();
        editing.toggle(Mark::Bold);
    };
    let mut editing = Editing::new(source);
    bold(&mut editing);
    assert_eq!(
        editing.document().source(),
        "**a**\n\n- **b**\n- ***c***\n\n| **d** | **e** |\n| --- | --- |\n| **f** |\n\n`g`\n\n**h [i](j)**\n\n**k**\n\n**l**"
    );
    assert!(editing.undo());
    assert_eq!(editing.document().source(), source);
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

/// What today's sample has, and the blocks it has none of.
const CORPUS: &str = concat!(
    include_str!("../../../../apps/client/src/editor/fixtures/corpus.md"),
    "\nA mark[^1] and :tada:.\n\n[^1]: Its text.\n\n<details open>\n<summary>Folded *title*</summary>\n\n",
    "Inside.\n\n- one\n- two\n\n<details>\n<summary></summary>\n\n```\n</details>\n```\n\n</details>\n\n</details>\n\nEnd\n",
);

mod random;
