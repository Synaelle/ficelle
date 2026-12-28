// SPDX-License-Identifier: AGPL-3.0-or-later

//! Random edits of random notes. After each one:
//!
//! - what is shown is what the Markdown reads as, read from scratch;
//! - the caret is between two characters of the note;
//! - no word is gone that was not selected or erased, and none came but what
//!   was typed or pasted.
//!
//! At the end all of it is taken back and done again. `ROUNDS` says how many
//! notes and `SEED` which ones. A failure is tried on smaller and smaller
//! notes, and the smallest one that still fails is shown.

use std::cmp::Ordering;
use std::panic::{AssertUnwindSafe, catch_unwind};

use pulldown_cmark::{Event, Parser, Tag, TagEnd};

use super::*;
use crate::rich::{Image, Object, Wrap};

/// A small generator, the same run every time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % sides as u64).unwrap()
    }

    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.roll(of.len())]
    }
}

/// Words to type, most of them signs that Markdown could take for its own.
const TYPED: [&str; 34] = [
    "a",
    " ",
    "*",
    "**",
    "_",
    "`",
    "[",
    "]",
    "#",
    "-",
    "1.",
    ">",
    "é",
    "\\",
    "&",
    "<b>",
    "~~",
    "$",
    "|",
    "```",
    "[!note]",
    "[^1]",
    "[[N]]",
    ":tada:",
    "=",
    "+",
    "---",
    "<br>",
    "</summary>",
    "x](y)",
    "&amp;",
    "  ",
    "~~~",
    "👩‍👩‍👧",
];

const PASTED: [&str; 14] = [
    "x **y**",
    "a\n\nb",
    "- a\n- b",
    "| a |\n|-|\n| b |",
    "```\nx\n```\n\nz",
    "1. a\n   - b\n\n     c\n2. d",
    "> [!tip] t\n> b\n>\n> - c",
    "<details>\n<summary>s</summary>\n\nb\n\n</details>",
    "# h\n\nx\ny",
    "[^2]: note\n\nend",
    "> q\n\n---\n\n$$\nx\n$$",
    "![a](b.png){width=20} [[N#H|l]]",
    "a\r\n\r\nb\r\n",
    "<div>\nx\n</div>\n\ny",
];

/// The lines of a block, with others in it down to `depth`.
fn block(dice: &mut Dice, depth: usize) -> Vec<String> {
    let own = |text: &str| text.split('\n').map(str::to_owned).collect::<Vec<_>>();
    let inside = |dice: &mut Dice| {
        let mut out = Vec::new();
        for index in 0..=dice.roll(3) {
            if index > 0 && dice.roll(8) > 0 {
                out.push(String::new());
            }
            out.extend(block(dice, depth - 1));
        }
        out
    };
    let set_in = |lines: Vec<String>, first: &str, later: &str| -> Vec<String> {
        let line = |(index, line): (usize, String)| {
            let before = if index == 0 { first } else { later };
            format!("{before}{line}").trim_end().to_owned()
        };
        lines.into_iter().enumerate().map(line).collect()
    };
    let kinds = if depth == 0 { 16 } else { 26 };
    match dice.roll(kinds) {
        0..=3 => own(dice.one(&[
            "one two",
            "**b** *i* `c`",
            "a  \nb",
            "x\ny",
            "é [l](u) ~~s~~",
        ])),
        4 => own("## head *two*"),
        5 => own("| a | b |\n| --- | :-: |\n| c | **d** |"),
        6 => own("a | b\n-|-\nc\n| e | f | g |"),
        7 => own(dice.one(&[
            "```js\nx = 1\n\n  y\n```",
            "~~~\n~~~",
            "    in\n\n      deep",
        ])),
        8 => own("---"),
        9 => own("$$\nx^2\n$$"),
        10 => own(dice.one(&[
            "- one\n- two\n  - three\n\n- [x] four",
            "- one\n\t- two\n\t\t1.\tthree\n\n\t\tmore\n\t- four",
            "-\tone\n\n\ttwo\n-\tthree",
        ])),
        11 => own("3. one\n4. two\n   text"),
        12 => own("<!-- said -->"),
        13 => own(dice.one(&["", "&nbsp;", "- \n- x", ">", "1. "])),
        14 => own("[^1]: a [^1] [[N|l]] <u>u</u>"),
        15 => own("![p](q.png){width=9}"),
        16 | 17 => {
            let lines = inside(dice);
            set_in(lines, "> ", "> ")
        }
        18 | 19 => {
            let mut lines = own(dice.one(&["[!note] title", "[!tip]", "[!x-y]- a **b**"]));
            lines.extend(inside(dice));
            set_in(lines, "> ", "> ")
        }
        20..=23 => {
            let (first, later) = dice.one(&[
                ("- ", "  "),
                ("1. ", "   "),
                ("- [ ] ", "  "),
                ("*   ", "    "),
            ]);
            let mut out = Vec::new();
            for _ in 0..=dice.roll(3) {
                out.extend(set_in(inside(dice), first, later));
            }
            out
        }
        _ => {
            let mut out = own(dice.one(&[
                "<details>\n<summary>sum *m*</summary>\n",
                "<details open>\n<summary></summary>\n",
                "<details><summary>s</summary>",
            ]));
            out.extend(inside(dice));
            out.extend(own("\n</details>"));
            out
        }
    }
}

fn note(dice: &mut Dice) -> String {
    match dice.roll(24) {
        0..3 => return CORPUS.to_owned(),
        3 => return CORPUS.repeat(6),
        _ => {}
    }
    let mut lines = Vec::new();
    for _ in 0..=dice.roll(7) {
        lines.extend(block(dice, 3));
        lines.extend(vec![String::new(); dice.one(&[0, 1, 1, 1, 1, 2, 3, 5])]);
    }
    if dice.roll(8) == 0 {
        lines.extend(["```".to_owned(), "open".to_owned()]);
    }
    lines.join(if dice.roll(5) == 0 { "\r\n" } else { "\n" })
}

/// The blocks of code of a note, as the parser alone reads them.
fn code_of(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for event in Parser::new_ext(source, crate::parse::OPTIONS) {
        match event {
            Event::Start(Tag::CodeBlock(_)) => {
                inside = true;
                out.push(String::new());
            }
            Event::End(TagEnd::CodeBlock) => inside = false,
            Event::Text(text) if inside => out.last_mut().unwrap().push_str(&text),
            _ => {}
        }
    }
    out.iter()
        .map(|text| text.replace("\r\n", "\n"))
        .map(|text| text.strip_suffix('\n').unwrap_or(&text).to_owned())
        .collect()
}

/// One thing done to a note.
#[derive(Debug, Clone, Copy)]
struct Done {
    anchor: Place,
    head: Place,
    action: usize,
    pick: usize,
}

/// What an action may do to the words.
#[derive(Debug)]
enum Words {
    /// They stay.
    Kept,
    /// These take the place of what is selected.
    Put(String),
    /// Those selected go, or what is right beside the caret.
    Erased,
    /// Anything: it was read as something else.
    Any,
}

const ACTIONS: usize = 64;
/// The one that is not only this device's.
const TAKE_IN: usize = 53;

#[expect(clippy::too_many_lines, reason = "one entry for each action")]
fn act(editing: &mut Editing, action: usize, pick: usize) -> Words {
    let of = |all: &[&'static str]| all[pick % all.len()];
    let head = editing.selection().head;
    let here = editing.document().row(head.row).clone();
    let Range { start, end } = editing.selection().range();
    let [first, last] = [start, end].map(|place| editing.document().row(place.row).clone());
    // Markdown shown as written is read again as it is typed in
    let raw = [&first, &last]
        .iter()
        .any(|row| matches!(row.kind, Kind::Block | Kind::Math));
    let caret = editing.selection().is_caret();
    let nothing = || Words::Put(String::new());
    match action {
        0 | 1 => {
            let fence = caret && editing.fence(head.row).is_some();
            let below = here.kind.cell() && caret;
            editing.enter();
            if fence || raw {
                Words::Any
            } else if below {
                Words::Kept
            } else {
                nothing()
            }
        }
        2 | 3 => {
            let undone = editing.turned;
            editing.backspace(pick.is_multiple_of(3));
            if undone || raw {
                Words::Any
            } else {
                Words::Erased
            }
        }
        4 | 5 => {
            editing.delete(pick.is_multiple_of(3));
            if raw { Words::Any } else { Words::Erased }
        }
        6 => {
            editing.indent();
            Words::Kept
        }
        7 => {
            editing.outdent();
            Words::Kept
        }
        8 => {
            editing.toggle_list(List::Bullets);
            Words::Kept
        }
        9 => {
            editing.toggle_list(List::Numbers);
            Words::Kept
        }
        10 => {
            editing.toggle_list(List::Tasks);
            Words::Kept
        }
        11 => {
            editing.toggle(Mark::Bold);
            Words::Kept
        }
        12 => {
            editing.toggle(Mark::Italic);
            Words::Kept
        }
        13 => {
            editing.toggle(Mark::Code);
            Words::Kept
        }
        14 => {
            editing.toggle(Mark::Underline);
            Words::Kept
        }
        15 => {
            editing.toggle(Mark::Strike);
            Words::Kept
        }
        16 => {
            editing.toggle_heading(u8::try_from(1 + pick % 6).unwrap());
            Words::Kept
        }
        17 => {
            let link = editing.link().is_some() || !caret;
            editing.set_link("https://example.org/a");
            if link {
                Words::Kept
            } else if raw {
                Words::Any
            } else {
                Words::Put("https://example.org/a".into())
            }
        }
        18 => {
            editing.set_link("");
            Words::Kept
        }
        19 | 20 => {
            editing.line_break();
            if raw {
                Words::Any
            } else if first.kind == Kind::Code {
                Words::Kept
            } else {
                nothing()
            }
        }
        21 => {
            editing.toggle_quote();
            Words::Kept
        }
        22 => {
            editing.toggle_code_block();
            Words::Kept
        }
        23 => {
            editing.insert_table();
            Words::Kept
        }
        24 | 25 => {
            editing.add([Side::Above, Side::Below, Side::Left, Side::Right][pick % 4]);
            Words::Kept
        }
        26 => {
            editing.delete_lines();
            Words::Any
        }
        27 => {
            editing.delete_columns();
            Words::Any
        }
        28 => {
            editing.delete_table();
            Words::Any
        }
        29 => {
            editing.align([Align::None, Align::Left, Align::Center, Align::Right][pick % 4]);
            Words::Kept
        }
        30 => {
            editing.next_cell(pick.is_multiple_of(2));
            Words::Kept
        }
        31..=33 => {
            let source = of(&PASTED);
            editing.paste_markdown(source);
            let whole = Document::new(source);
            if raw || !tags(&whole).is_empty() {
                Words::Any
            } else if first.kind == Kind::Code {
                Words::Put(source.to_owned())
            } else {
                Words::Put(said(&whole))
            }
        }
        34 | 35 => {
            let text = ["a\nb", "x\r\n\r\ny z\r\n", "- a\n\t- b\n", "**\n# "][pick % 4];
            editing.paste(text);
            if raw {
                Words::Any
            } else {
                Words::Put(text.to_owned())
            }
        }
        36 => {
            let text = ["に", "にほん", "é", " "][pick % 4];
            editing.compose(None, text, pick % 8 > 3);
            if raw {
                Words::Any
            } else {
                Words::Put(text.to_owned())
            }
        }
        37 => {
            editing.set_language(head.row, of(&["", "js", "c++"]));
            Words::Kept
        }
        38 => {
            editing.tick(head.row);
            Words::Kept
        }
        39 => {
            let image = Image {
                alt: "a]b".into(),
                url: "x (1).png".into(),
                width: Some(40),
                wrap: Wrap::Left,
                ..Image::default()
            };
            let written = image.write();
            editing.insert_image(image);
            if raw { Words::Any } else { Words::Put(written) }
        }
        40 => {
            let rows = editing.document().rows().enumerate();
            let place = rows
                .filter_map(|(row, words)| {
                    Some(Place {
                        row,
                        at: words.rich.text().find(crate::rich::ATOM)?,
                    })
                })
                .find(|place| editing.image(*place).is_some());
            if let Some(place) = place {
                let mut image = editing.image(place).unwrap().clone();
                image.width = Some(7);
                editing.set_image(place, image);
                return Words::Any;
            }
            Words::Kept
        }
        41 => {
            let object = Object::Footnote("1".into());
            editing.insert_atom(object, "[^1]".into());
            if raw {
                Words::Any
            } else {
                Words::Put("[^1]".into())
            }
        }
        42 => {
            editing.cut();
            if raw { Words::Any } else { nothing() }
        }
        43 => {
            editing.undo();
            Words::Any
        }
        44 => {
            editing.redo();
            Words::Any
        }
        45 => {
            let step = [
                Step::Left,
                Step::Right,
                Step::WordLeft,
                Step::WordRight,
                Step::RowStart,
                Step::RowEnd,
                Step::Start,
                Step::End,
            ][pick % 8];
            editing.go(step, pick % 16 > 7);
            Words::Kept
        }
        46 => {
            match pick % 4 {
                0 => editing.select_word(head),
                1 => editing.select_row(head),
                2 => editing.write_at_end(),
                _ => editing.select_all(),
            }
            Words::Kept
        }
        47 => {
            editing.make_text();
            Words::Kept
        }
        48 => {
            editing.delete_line();
            Words::Any
        }
        49 => {
            editing.set_raw(true);
            editing.set_raw(false);
            Words::Kept
        }
        50 => {
            let copied = editing.selected_markdown();
            let whole = Document::new(&*copied);
            // what is copied reads as what was selected
            if !raw && !caret && first.kind != Kind::Code && pick.is_multiple_of(2) {
                editing.paste_markdown(&copied);
                let html = !tags(&whole).is_empty();
                return if html {
                    Words::Any
                } else {
                    Words::Put(said(&whole))
                };
            }
            Words::Kept
        }
        51 => {
            // an input method changes its mind
            let len = here.rich.len();
            let over = (0..=head.at).rev().find(|at| {
                here.rich.text().is_char_boundary(*at) && (*at + 3 <= head.at || *at == 0)
            });
            editing.compose(over.map(|at| at..head.at.min(len)), "に", true);
            editing.composed();
            Words::Any
        }
        52 => {
            let images = editing
                .document()
                .rows()
                .enumerate()
                .filter_map(|(row, words)| {
                    let at = words.rich.text().rfind(crate::rich::ATOM)?;
                    Some(Place { row, at })
                });
            let image = images
                .filter(|place| editing.image(*place).is_some())
                .last();
            if let Some(image) = image {
                editing.move_image(image, head, pick.is_multiple_of(4));
            }
            Words::Any
        }
        TAKE_IN => {
            // another device added a line, or took one away
            let mut lines: Vec<&str> = editing.document().source().split('\n').collect();
            let at = pick % lines.len();
            if pick.is_multiple_of(2) {
                lines.insert(at, "from *elsewhere*");
            } else {
                lines.remove(at);
            }
            let source = lines.join("\n");
            editing.take_in(&source);
            assert_eq!(editing.document().source(), source);
            Words::Any
        }
        54 => {
            editing.set_raw(true);
            match pick % 4 {
                0 => editing.insert("- "),
                1 => editing.enter(),
                2 => editing.backspace(false),
                _ => editing.paste("```\nx"),
            }
            editing.set_raw(false);
            Words::Any
        }
        _ => {
            let text = of(&TYPED);
            editing.insert(text);
            if editing.turned || raw {
                Words::Any
            } else {
                Words::Put(text.to_owned())
            }
        }
    }
}

fn said(document: &Document) -> String {
    document
        .rows()
        .map(|row| bare(&row.rich.spelled()))
        .collect()
}

/// The rows that are the tags of a section shown as written: moved, they can
/// be one, and the tags are no words any more.
fn tags(document: &Document) -> Vec<String> {
    let html = document.rows().filter(|row| row.kind == Kind::Block);
    html.filter_map(|row| {
        // a comment left open takes in all that is under it
        if row.rich.text().contains("<!--") && !row.rich.text().contains("-->") {
            return Some("<!--".to_owned());
        }
        let text = bare(row.rich.text());
        (text.contains("details") || text.contains("summary")).then_some(text)
    })
    .collect()
}

/// Without spaces, which Markdown does not keep everywhere.
fn bare(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The words before and after what is selected, and those between.
fn around(editing: &Editing) -> (String, String, String) {
    let document = editing.document();
    let Range { start, end } = editing.selection().range();
    let cells = editing.cells(false);
    let (mut before, mut inside, mut after) = (String::new(), String::new(), String::new());
    for (index, row) in document.rows().enumerate() {
        let part = |range: Range<usize>| bare(&row.rich.slice(range).spelled());
        let len = row.rich.len();
        if let Some(cells) = &cells {
            if cells.contains(index) && cells.table.contains(&index) {
                inside += &part(0..len);
            } else if index < cells.rows().next().unwrap() {
                before += &part(0..len);
            } else {
                after += &part(0..len);
            }
            continue;
        }
        let cut = |place: Place| match index.cmp(&place.row) {
            Ordering::Less => len,
            Ordering::Equal => place.at,
            Ordering::Greater => 0,
        };
        let (from, to) = (cut(start), cut(end));
        before += &part(0..from);
        inside += &part(from..to.max(from));
        after += &part(to.max(from)..len);
    }
    (before, inside, after)
}

/// Does it, and says what went wrong, its kind first.
fn check(editing: &mut Editing, done: Done) -> Result<(), String> {
    let source = editing.document().source().to_owned();
    if Document::new(&*source).source() != source {
        return Err("opened: a note is changed by being opened".into());
    }
    if done.anchor != done.head || editing.selection().head != done.head {
        editing.select(done.anchor, done.head);
    }
    if editing.document().source() != source {
        return Err("selected: a note is changed by a selection".into());
    }
    let html = tags(editing.document());
    let (before, inside, after) = around(editing);
    let whole = said(editing.document());
    let words =
        catch_unwind(AssertUnwindSafe(|| act(editing, done.action, done.pick))).map_err(|why| {
            let why = why
                .downcast::<String>()
                .map_or_else(|_| "?".to_owned(), |why| *why);
            format!("panicked: {why}")
        })?;
    let document = editing.document();
    let again = Document::new(document.source());
    let mut shown = document.clone();
    shown.set_open_line(None);
    if let Some(row) = shown.rows().zip(again.rows()).position(|(a, b)| a != b) {
        return Err(format!(
            "rows: {:#?}\nread as {:#?}",
            shown.row(row),
            again.row(row)
        ));
    }
    if shown.len() != again.len() {
        return Err(format!(
            "count: {} rows, read as {}",
            shown.len(),
            again.len()
        ));
    }
    for place in [editing.selection().anchor, editing.selection().head] {
        let inside = place.row < document.len()
            && document
                .row(place.row)
                .rich
                .text()
                .is_char_boundary(place.at);
        if !inside {
            return Err(format!("caret: {place:?} is not in the note"));
        }
    }
    let now = said(document);
    let (fine, meant) = match &words {
        _ if tags(document) != html || html.iter().any(|tag| tag == "<!--") => {
            (true, String::new())
        }
        Words::Any => (true, String::new()),
        Words::Kept => (now == whole, whole),
        Words::Put(text) => {
            // cells are not side by side: the words go in one of them
            let meant = format!("{before}{}{after}", bare(text));
            let mut same = [now.as_bytes().to_vec(), meant.as_bytes().to_vec()];
            for bytes in &mut same {
                bytes.sort_unstable();
            }
            (
                now == meant || editing.cells(true).is_some() && same[0] == same[1],
                meant,
            )
        }
        Words::Erased if inside.is_empty() => {
            // a word at most, beside the caret
            let gone = whole.len().saturating_sub(now.len());
            let (now, all) = (now.as_bytes(), whole.as_bytes());
            let mut starts = before.len().saturating_sub(gone)..=before.len().min(now.len());
            let one = gone < 400
                && starts.any(|at| {
                    now[..at] == all[..at] && now[at..] == all[(at + gone).min(all.len())..]
                });
            (one, whole)
        }
        Words::Erased => (
            now == format!("{before}{after}"),
            format!("{before}{after}"),
        ),
    };
    if !fine {
        return Err(format!("words: {words:?}\nmeant {meant}\nfound {now}"));
    }
    Ok(())
}

/// Where the table, the callout or the section around `row` starts.
fn whole(editing: &Editing, row: usize) -> usize {
    let levels = &editing.document.row(row).levels;
    let held = levels
        .iter()
        .position(blocks::holds)
        .map(|depth| editing.inside(row, depth));
    let table = editing.document.table(row);
    held.or(table).map_or(row, |rows| rows.start)
}

/// [`check`] when even reading the note can go wrong.
fn caught(editing: &mut Editing, done: Done) -> Result<(), String> {
    catch_unwind(AssertUnwindSafe(|| check(editing, done)))
        .unwrap_or_else(|_| Err("not read:".to_owned()))
}

/// What goes wrong when it is all done to `source`.
fn fails(source: &str, steps: &[Done]) -> Option<String> {
    let mut editing = Editing::new(source);
    steps
        .iter()
        .find_map(|done| caught(&mut editing, *done).err())
}

/// The smallest note and steps found that fail in the same way.
fn smallest(source: &str, steps: &[Done], kind: &str) -> (String, Vec<Done>) {
    let same = |source: &str, steps: &[Done]| {
        catch_unwind(|| fails(source, steps))
            .ok()
            .flatten()
            .is_some_and(|found| found.split(':').next() == kind.split(':').next())
    };
    // the same places, or all those close enough, in a note with less in it
    let anywhere = |source: &str, steps: &[Done]| -> Option<Vec<Done>> {
        if same(source, steps) {
            return Some(steps.to_vec());
        }
        let document = Document::new(source);
        let rows = document.len();
        let first = steps[0];
        let mut tries = 0;
        for row in 0..rows {
            for to in 0..rows {
                if first.anchor == first.head && row != to
                    || row.abs_diff(to) > first.anchor.row.abs_diff(first.head.row)
                {
                    continue;
                }
                let ends = |row: usize, at: usize| {
                    let len = document.row(row).rich.len();
                    let mut ends = vec![0, at.min(len), len / 2, len];
                    ends.dedup();
                    ends
                };
                for at in ends(row, first.anchor.at) {
                    for until in ends(to, first.head.at) {
                        let (anchor, head) = (Place { row, at }, Place { row: to, at: until });
                        if first.anchor == first.head && anchor != head {
                            continue;
                        }
                        tries += 1;
                        let mut moved = steps.to_vec();
                        let by = row.cast_signed() - first.anchor.row.cast_signed();
                        for step in &mut moved {
                            step.anchor.row = step.anchor.row.saturating_add_signed(by);
                            step.head.row = step.head.row.saturating_add_signed(by);
                        }
                        (moved[0].anchor, moved[0].head) = (anchor, head);
                        if tries < 1500 && same(source, &moved) {
                            return Some(moved);
                        }
                    }
                }
            }
        }
        None
    };
    let (mut source, mut steps) = (source.to_owned(), steps.to_vec());
    let mut size = source.lines().count().max(1);
    loop {
        let lines: Vec<&str> = source.split_inclusive('\n').collect();
        let mut smaller = None;
        for from in (0..lines.len()).step_by(size) {
            let to = (from + size).min(lines.len());
            let less = lines[..from].concat() + &lines[to..].concat();
            if let Some(found) = anywhere(&less, &steps) {
                smaller = Some((less, found));
                break;
            }
        }
        match smaller {
            Some(found) => (source, steps) = found,
            None if size > 1 => size = size.div_ceil(2),
            None => break,
        }
    }
    let mut at = 0;
    while at < source.len() {
        let mut less = source.clone();
        if source.is_char_boundary(at) {
            less.remove(at);
            if let Some(found) = anywhere(&less, &steps) {
                (source, steps) = (less, found);
                continue;
            }
        }
        at += 1;
    }
    (source, steps)
}

#[test]
fn nothing_breaks_a_note() {
    let number =
        |name: &str, or: u64| std::env::var(name).map_or(or, |value| value.parse().unwrap());
    let mut dice = Dice(number("SEED", 11) * 2 + 1);
    let mut edits = 0;
    for _ in 0..number("ROUNDS", 60) {
        let source = note(&mut dice);
        let mut editing = Editing::new(&*source);
        // what the parser knows nothing of changes what is in them, and of a
        // tab only a part can be theirs
        if !["<details", "[!", "[^", "\t"]
            .iter()
            .any(|sign| source.contains(sign))
        {
            let rows = editing.document().rows();
            let code = rows.filter(|row| row.kind == Kind::Code);
            let code: Vec<_> = code.map(|row| row.rich.text().to_owned()).collect();
            assert_eq!(code, code_of(&source), "{source}");
        }
        let mut steps: Vec<(String, Done)> = Vec::new();
        for _ in 0..40 {
            let document = editing.document();
            let place = |dice: &mut Dice, row: usize| Place {
                row,
                at: match (dice.roll(3), document.row(row).rich.len()) {
                    (0, _) => 0,
                    (1, len) => len,
                    (_, len) => (0..=dice.roll(len + 1))
                        .rev()
                        .find(|at| document.row(row).rich.text().is_char_boundary(*at))
                        .unwrap(),
                },
            };
            let row = dice.roll(document.len());
            let head = place(&mut dice, row);
            let anchor = match dice.roll(12) {
                0..=6 => head,
                7..=9 => {
                    let near = (row + dice.roll(7))
                        .saturating_sub(3)
                        .min(document.len() - 1);
                    place(&mut dice, near)
                }
                10 => {
                    let far = dice.roll(document.len());
                    place(&mut dice, far)
                }
                // all of the table, the callout or the section it is in
                _ => {
                    let whole = whole(&editing, row);
                    Place { row: whole, at: 0 }
                }
            };
            // often on where the last one ended
            let kept = editing.selection();
            let (anchor, head) = if dice.roll(3) == 0 {
                (kept.anchor, kept.head)
            } else {
                (anchor, head)
            };
            let done = Done {
                anchor,
                head,
                action: dice.roll(ACTIONS),
                pick: dice.roll(1000),
            };
            steps.push((document.source().to_owned(), done));
            edits += 1;
            if let Err(wrong) = caught(&mut editing, done) {
                std::panic::set_hook(Box::new(|_| {}));
                // from the note just before, or with the steps that led to it
                let shorter = (1..=steps.len()).find_map(|count| {
                    let last = &steps[steps.len() - count..];
                    let steps: Vec<_> = last.iter().map(|(_, done)| *done).collect();
                    let found = catch_unwind(|| fails(&last[0].0, &steps)).ok().flatten()?;
                    Some((last[0].0.clone(), steps, found))
                });
                let (source, steps, wrong) = shorter.unwrap_or((source, Vec::new(), wrong));
                let (source, steps) = smallest(&source, &steps, &wrong);
                drop(std::panic::take_hook());
                let mut editing = Editing::new(&*source);
                let wrong = steps
                    .iter()
                    .find_map(|done| caught(&mut editing, *done).err())
                    .unwrap_or(wrong);
                panic!(
                    "after {edits} edits, {steps:?}\n--- was\n{source:?}\n--- is\n{:?}\n--- {wrong}",
                    editing.document().source()
                );
            }
        }
        let last = editing.document().source().to_owned();
        while editing.redo() {}
        let end = editing.document().source().to_owned();
        while editing.undo() {}
        if steps.iter().any(|(_, done)| done.action == TAKE_IN) {
            // what came from elsewhere is not taken back
            continue;
        }
        assert_eq!(editing.document().source(), source);
        assert!(editing.document().rows().eq(Document::new(&*source).rows()));
        while editing.redo() {}
        assert_eq!(editing.document().source(), end, "after {last}");
    }
}

/// Words carried with the mouse, `ROUNDS` and `SEED` as above: each letter is
/// still in the note, the ones copied twice, and one step takes it back.
#[test]
fn carried_words_stay_in_the_note() {
    let number =
        |name: &str, or: u64| std::env::var(name).map_or(or, |value| value.parse().unwrap());
    let sorted = |text: &str| {
        let mut signs: Vec<char> = bare(text).chars().collect();
        signs.sort_unstable();
        signs
    };
    let mut dice = Dice(number("SEED", 11) * 2 + 1);
    let (mut carried, mut refused) = (0, 0);
    for _ in 0..number("ROUNDS", 15) {
        let source = note(&mut dice);
        for _ in 0..40 {
            let mut editing = Editing::new(&*source);
            if dice.roll(12) == 0 {
                editing.set_raw(true);
            }
            let document = editing.document().clone();
            let row = dice.roll(document.len());
            let mut place = |near: Option<usize>| {
                let row = match near {
                    Some(row) => (row + dice.roll(5)).saturating_sub(2),
                    None => dice.roll(document.len()),
                };
                let row = row.min(document.len() - 1);
                let text = document.row(row).rich.text();
                let at = text.floor_char_boundary(dice.roll(text.len() + 1));
                Place { row, at }
            };
            let (anchor, head) = (place(Some(row)), place(Some(row)));
            let to = place(None);
            let copy = dice.roll(4) == 0;
            editing.select(anchor, head);
            if !editing.lands(to, copy) {
                continue;
            }
            let selected: String = editing
                .parts()
                .into_iter()
                .map(|(row, range)| document.row(row).rich.slice(range).spelled())
                .collect();
            let was = said(&document);
            let told = format!("{anchor:?} to {head:?}, at {to:?}, copy {copy}\n{source:?}");
            let done = catch_unwind(AssertUnwindSafe(|| editing.move_words(to, copy)))
                .unwrap_or_else(|_| panic!("panicked: {told}"));
            let now = editing.document().source().to_owned();
            if !done {
                assert_eq!(now, source, "{told}");
                let html = (anchor.row.min(head.row)..=anchor.row.max(head.row))
                    .any(|row| document.row(row).kind == Kind::Block);
                // Markdown keeps no spaces at the start of a line
                if !bare(&selected).is_empty() && !html {
                    refused += 1;
                    if std::env::var_os("SHOW").is_some() {
                        println!("refused: {told}");
                    }
                }
                continue;
            }
            carried += 1;
            let mut shown = editing.document().clone();
            shown.set_open_line(None);
            let again = Document::new(&*now);
            if !document.raw() {
                assert!(shown.rows().eq(again.rows()), "{told}\n{now:?}");
            }
            let selection = editing.selection();
            assert_eq!(editing.settled_selection(selection), selection, "{told}");
            // in code an address is written beside its words, and what is left
            // of a formula is closed again
            let plain = |row: usize| {
                let kind = document.row(row).kind;
                matches!(kind, Kind::Code | Kind::Source)
                    || kind == Kind::Divider
                    || document.row(row).styled()
            };
            let reads = document.row(to.row).kind != Kind::Code;
            let fine = [anchor.row, head.row, to.row].into_iter().all(plain);
            if reads && fine && tags(&document) == tags(&shown) {
                let meant = if copy { was + &selected } else { was };
                assert_eq!(sorted(&said(&shown)), sorted(&meant), "{told}\n{now:?}");
            }
            assert!(editing.undo());
            assert_eq!(editing.document().source(), source, "{told}");
            assert!(editing.redo());
            assert_eq!(editing.document().source(), now, "{told}");
        }
    }
    println!("{carried} carried, {refused} refused");
    assert!(refused * 20 < carried, "{refused} refused of {carried}");
}
