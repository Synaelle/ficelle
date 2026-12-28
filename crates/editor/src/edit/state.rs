// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the caret is in, for the buttons and the menu around the note.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use super::{Editing, List};
use crate::document::Place;
use crate::rich::{Mark, Object};
use crate::row::{Kind, Level};

/// Which buttons of the note are lit.
#[expect(clippy::struct_excessive_bools, reason = "each is on or off by itself")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Formats {
    /// Bold words.
    pub bold: bool,
    /// Italic ones.
    pub italic: bool,
    /// Ones struck through.
    pub strike: bool,
    /// Code in a line.
    pub code: bool,
    /// In a link.
    pub link: bool,
    /// A heading of any depth.
    pub heading: bool,
    /// A list with bullets.
    pub bullets: bool,
    /// A list with numbers.
    pub numbers: bool,
    /// A checklist.
    pub tasks: bool,
    /// A quote.
    pub quote: bool,
    /// A block of code.
    pub code_block: bool,
    /// In a table, where there can be no other.
    pub table: bool,
    /// The note is shown as written: nothing here is of use.
    pub raw: bool,
}

/// What a click on something in the text leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// The address of a link.
    Link(String),
    /// A note by its title, and a heading in it.
    Note(String, String),
}

impl Editing {
    /// What the buttons show for what is selected.
    #[must_use]
    pub fn formats(&self) -> Formats {
        if self.document.raw() {
            return Formats {
                raw: true,
                ..Formats::default()
            };
        }
        let range = self.selection.range();
        let mut rows = (range.start.row..=range.end.row).map(|row| self.document.row(row).kind);
        let list = self.list();
        Formats {
            bold: self.has(Mark::Bold),
            italic: self.has(Mark::Italic),
            strike: self.has(Mark::Strike),
            code: self.has(Mark::Code),
            link: self.link().is_some(),
            heading: rows.clone().all(|kind| matches!(kind, Kind::Heading(_))),
            bullets: list == Some(List::Bullets),
            numbers: list == Some(List::Numbers),
            tasks: list == Some(List::Tasks),
            quote: self.quoted(),
            code_block: rows.all(|kind| kind == Kind::Code),
            table: self.document.row(self.selection.head.row).kind.cell(),
            raw: false,
        }
    }

    /// Whether everything selected is in a quote.
    fn quoted(&self) -> bool {
        let range = self.selection.range();
        (range.start.row..=range.end.row)
            .all(|row| self.document.row(row).levels.contains(&Level::Quote))
    }

    /// Whether the checkbox of the item `row` is in is ticked. `None` when it
    /// has none.
    #[must_use]
    pub fn task(&self, row: usize) -> Option<bool> {
        match self.document.row(row).levels.last() {
            Some(Level::Item(item)) => item.task,
            _ => None,
        }
    }

    /// What the first link in what is selected leads to, or the one at the
    /// caret.
    pub(crate) fn target(&self) -> Option<Target> {
        let Range { start, end } = self.selection.range();
        let rich = &self.document.row(start.row).rich;
        let end = if end.row == start.row {
            end.at
        } else {
            rich.len()
        };
        let own = |over: &dyn Fn(&Range<usize>) -> bool| {
            let mut stretches = rich.stretches().filter(|(range, _)| over(range));
            stretches.find_map(|(_, style)| {
                let object = style.atom.as_deref().map(|atom| &atom.object);
                if let Some(Object::Note { title, heading, .. }) = object {
                    return Some(Target::Note(title.clone(), heading.clone()));
                }
                let link = style.link.as_ref()?;
                Some(Target::Link(link.url.clone()))
            })
        };
        if start.at < end {
            return own(&|range| range.start < end && range.end > start.at);
        }
        // the caret at the end of a link is at that link still
        own(&|range| range.contains(&start.at)).or_else(|| own(&|range| range.end == start.at))
    }

    /// Selects the word at `place`, for the menu. Between two words the caret
    /// goes there.
    pub fn select_around(&mut self, place: Place) {
        let place = self.nearest(place);
        let text = self.document.row(place.row).rich.text();
        let word = |sign: &&str| {
            sign.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '\'' | '’' | '-'))
        };
        let before = text[..place.at].graphemes(true).rev().take_while(word);
        let after = text[place.at..].graphemes(true).take_while(word);
        let from = place.at - before.map(str::len).sum::<usize>();
        let to = place.at + after.map(str::len).sum::<usize>();
        self.select(Place { at: from, ..place }, Place { at: to, ..place });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(source: &str, anchor: (usize, usize), head: (usize, usize)) -> Editing {
        let mut editing = Editing::new(source);
        let place = |(row, at)| Place { row, at };
        editing.select(place(anchor), place(head));
        editing
    }

    fn lit(source: &str, anchor: (usize, usize), head: (usize, usize)) -> Vec<&'static str> {
        let formats = at(source, anchor, head).formats();
        [
            (formats.bold, "bold"),
            (formats.italic, "italic"),
            (formats.strike, "strike"),
            (formats.code, "code"),
            (formats.link, "link"),
            (formats.heading, "heading"),
            (formats.bullets, "bullets"),
            (formats.numbers, "numbers"),
            (formats.tasks, "tasks"),
            (formats.quote, "quote"),
            (formats.code_block, "code block"),
            (formats.table, "table"),
            (formats.raw, "raw"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect()
    }

    #[test]
    fn lights_what_the_caret_is_in() {
        let caret = |source, place| lit(source, place, place);
        assert!(caret("one", (0, 1)).is_empty());
        assert_eq!(caret("**one *two***", (0, 5)), ["bold", "italic"]);
        assert_eq!(caret("~~one~~ `two`", (0, 2)), ["strike"]);
        assert_eq!(caret("~~one~~ `two`", (0, 5)), ["code"]);
        assert_eq!(caret("[one](two)", (0, 1)), ["link"]);
        assert_eq!(caret("### one", (0, 1)), ["heading"]);
        assert_eq!(caret("- one", (0, 1)), ["bullets"]);
        assert_eq!(caret("> 1. one", (0, 1)), ["numbers", "quote"]);
        assert_eq!(caret("- [x] one", (0, 1)), ["tasks"]);
        assert_eq!(caret("```\none\n```", (0, 1)), ["code block"]);
        assert_eq!(caret("| one |\n| --- |", (0, 1)), ["table"]);
        assert!(caret("> [!note] one", (0, 1)).is_empty());
    }

    #[test]
    fn lights_what_all_of_the_selection_is() {
        assert_eq!(lit("**one** two", (0, 0), (0, 3)), ["bold"]);
        assert!(lit("**one** two", (0, 0), (0, 5)).is_empty());
        assert_eq!(lit("# one\n\n## two", (0, 0), (1, 1)), ["heading"]);
        assert!(lit("# one\n\ntwo", (0, 0), (1, 1)).is_empty());
        assert_eq!(lit("- one\n- two", (0, 0), (1, 1)), ["bullets"]);
    }

    #[test]
    fn nothing_but_raw_is_lit_in_the_raw_view() {
        let mut editing = at("**one**", (0, 1), (0, 1));
        editing.set_raw(true);
        let raw = Formats {
            raw: true,
            ..Formats::default()
        };
        assert_eq!(editing.formats(), raw);
    }

    #[test]
    fn a_new_style_is_lit_before_it_is_typed_in() {
        let mut editing = at("one ", (0, 4), (0, 4));
        editing.toggle(Mark::Bold);
        assert!(editing.formats().bold);
    }

    #[test]
    fn takes_the_word_under_the_pointer() {
        let word = |source: &str, at| {
            let mut editing = Editing::new(source);
            editing.select_around(Place { row: 0, at });
            editing.selected_text()
        };
        assert_eq!(word("one two-three four", 6), "two-three");
        assert_eq!(word("one two", 3), "one");
        assert_eq!(word("one, two", 4), "");
        assert_eq!(word("l’été_2 fini", 3), "l’été_2");
        assert_eq!(word("e\u{301}te\u{301}", 0), "e\u{301}te\u{301}");
        assert_eq!(word("", 0), "");
    }

    #[test]
    fn finds_where_a_link_leads() {
        let link = |url: &str| Some(Target::Link(url.into()));
        let note = |title: &str, heading: &str| Some(Target::Note(title.into(), heading.into()));
        let caret = |source, place| at(source, place, place).target();
        assert_eq!(caret("a [b](c) d", (0, 2)), link("c"));
        assert_eq!(caret("a [b](c) d", (0, 3)), link("c"));
        assert_eq!(caret("a [b](c) d", (0, 1)), None);
        assert_eq!(caret("[[N#H]]", (0, 0)), note("N", "H"));
        assert_eq!(caret("[[N#H]]", (0, 3)), note("N", "H"));
        assert_eq!(caret("[a](b)[c](d)", (0, 1)), link("d"));
        assert_eq!(at("see[it](c)", (0, 0), (0, 5)).target(), link("c"));
        assert_eq!(at("[it](c) see", (0, 3), (0, 6)).target(), None);
    }

    #[test]
    fn knows_a_task_by_any_of_its_lines() {
        let editing = Editing::new("- [x] a\n\n  b\n- [ ] c\n- d\n\ne");
        let tasks: Vec<_> = (0..5).map(|row| editing.task(row)).collect();
        assert_eq!(tasks, [Some(true), Some(true), Some(false), None, None]);
    }
}
